//! Follows flows and gives each packet a decision (HAM-0023, "Flow handling").
use crate::bcast;
use crate::hello::{self, Check};
use crate::quac;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The first 16384 bytes of each direction are read; a longer hello is refused.
pub const MAX_BUF: usize = 16384;
/// At most this many flows are tracked; at the limit new flows are dropped.
pub const MAX_FLOWS: usize = 4096;
/// A flow not decided within this time is forgotten.
pub const UNDECIDED_SECS: u64 = 30;
/// A flow judged bad is remembered this long so that its packets are dropped without more reading.
pub const BAD_SECS: u64 = 60;
/// A flow that passed is remembered this long, for packets that were already queued when it was marked.
pub const PASSED_SECS: u64 = 10;

// [@ANCHOR: hams_flow_inspect_kind]
/// What a flow on an inspected port must look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// TCP 8443: RFC 9150 TLS.
    Tls,
    /// TCP 2022: ssh with cipher none.
    Ssh,
    /// TCP 80: plain HTTP.
    Plain,
    /// UDP 53: plain DNS.
    Dns,
}

impl Kind {
    // [@ANCHOR: hams_flow_inspect_kind_name]
    /// The name used in counters and logs.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Tls => "tls",
            Kind::Ssh => "ssh",
            Kind::Plain => "plain",
            Kind::Dns => "dns",
        }
    }
    // [@ANCHOR: hams_flow_inspect_kind_tcp_port]
    fn tcp(port: u16) -> Option<Kind> {
        match port {
            8443 => Some(Kind::Tls),
            2022 => Some(Kind::Ssh),
            80 => Some(Kind::Plain),
            _ => None,
        }
    }
}

// [@ANCHOR: hams_flow_inspect_decision]
/// What to do with one queued packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Let this packet pass; the flow is not decided yet.
    Accept,
    /// Let this packet pass and mark the flow so later packets bypass the queue.
    AcceptMark,
    /// Drop it: the kind (or "-") and the cause.
    Drop(&'static str, &'static str),
}

// [@ANCHOR: hams_flow_inspect_addr]
type Addr = (u8, [u8; 16]);
// [@ANCHOR: hams_flow_inspect_flow_key]
type Key = (Addr, u16, Addr, u16);

// [@ANCHOR: hams_flow_inspect_tcp_direction]
#[derive(Default)]
struct Dir {
    next: Option<u32>,
    buf: Vec<u8>,
    done: bool,
}

// [@ANCHOR: hams_flow_inspect_tcp_flow]
struct Flow {
    kind: Kind,
    c: Dir,
    s: Dir,
    bad: Option<&'static str>,
    passed: bool,
    last: Instant,
}

// [@ANCHOR: hams_flow_inspect_struct_pkt]
/// The parsed fields of one IP packet.
struct Pkt<'a> {
    src: Addr,
    dst: Addr,
    sport: u16,
    dport: u16,
    tcp: Option<(u32, u8)>,
    payload: &'a [u8],
}

// [@ANCHOR: hams_flow_inspect_parse_ip]
fn parse(p: &[u8]) -> Result<Pkt<'_>, &'static str> {
    let (src, dst, proto, off) = match p.first().map(|b| b >> 4) {
        Some(4) if p.len() >= 20 => {
            let ihl = usize::from(p[0] & 15) * 4;
            if p[6] & 0x3f != 0 || p[7] != 0 {
                return Err("fragment");
            }
            let mut a = [0u8; 16];
            let mut b = [0u8; 16];
            a[..4].copy_from_slice(&p[12..16]);
            b[..4].copy_from_slice(&p[16..20]);
            ((4, a), (4, b), p[9], ihl)
        }
        Some(6) if p.len() >= 40 => {
            let mut a = [0u8; 16];
            let mut b = [0u8; 16];
            a.copy_from_slice(&p[8..24]);
            b.copy_from_slice(&p[24..40]);
            ((6, a), (6, b), p[6], 40)
        }
        _ => return Err("unparsable"),
    };
    let l4 = p.get(off..).ok_or("unparsable")?;
    match proto {
        6 if l4.len() >= 20 => {
            let hl = usize::from(l4[12] >> 4) * 4;
            Ok(Pkt {
                src,
                dst,
                sport: u16::from_be_bytes([l4[0], l4[1]]),
                dport: u16::from_be_bytes([l4[2], l4[3]]),
                tcp: Some((u32::from_be_bytes([l4[4], l4[5], l4[6], l4[7]]), l4[13])),
                payload: l4.get(hl..).ok_or("unparsable")?,
            })
        }
        17 if l4.len() >= 8 => Ok(Pkt {
            src,
            dst,
            sport: u16::from_be_bytes([l4[0], l4[1]]),
            dport: u16::from_be_bytes([l4[2], l4[3]]),
            tcp: None,
            payload: &l4[8..],
        }),
        6 | 17 => Err("unparsable"),
        0 | 43 | 44 | 60 if p[0] >> 4 == 6 => Err("ipv6 extension header"),
        _ => Err("not tcp or udp"),
    }
}

// [@ANCHOR: hams_flow_inspect_inspector]
/// The flows being followed, and the counters.
#[derive(Default)]
pub struct Inspector {
    flows: HashMap<Key, Flow>,
    quac: quac::Table,
    /// Counters by name: `passed`, and `dropped_<kind>_<cause>`.
    pub counts: HashMap<String, u64>,
}

impl Inspector {
    /// An empty inspector.
    pub fn new() -> Self {
        Self::default()
    }

    fn count(&mut self, name: String) {
        *self.counts.entry(name).or_insert(0) += 1;
    }

    // [@ANCHOR: hams_flow_inspect_packet]
    /// The decision for one IP packet queued by nftables, counted.
    pub fn packet(&mut self, ip: &[u8], now: Instant) -> Decision {
        let d = self.decide(ip, now);
        match d {
            Decision::Drop(kind, cause) => {
                self.count(format!("dropped_{kind}_{}", cause.replace(' ', "_")))
            }
            Decision::Accept | Decision::AcceptMark => {}
        }
        d
    }

    // [@ANCHOR: hams_flow_inspect_decide]
    fn decide(&mut self, ip: &[u8], now: Instant) -> Decision {
        let p = match parse(ip) {
            Ok(p) => p,
            Err(why) => return Decision::Drop("-", why),
        };
        let Some((seq, flags)) = p.tcp else {
            return self.udp(&p, now);
        };
        let fwd: Key = (p.src, p.sport, p.dst, p.dport);
        let rev: Key = (p.dst, p.dport, p.src, p.sport);
        let (syn, ack) = (flags & 2 != 0, flags & 0x10 != 0);
        if syn && !ack {
            let Some(kind) = Kind::tcp(p.dport) else {
                return Decision::Drop("-", "unexpected port");
            };
            if let Some(f) = self.flows.get(&fwd) {
                return match f.bad {
                    Some(_) => Decision::Drop(kind.name(), "bad flow"),
                    None => Decision::Accept,
                };
            }
            if self.flows.len() >= MAX_FLOWS {
                return Decision::Drop(kind.name(), "table full");
            }
            let c = Dir {
                next: Some(seq.wrapping_add(1)),
                ..Dir::default()
            };
            self.flows.insert(
                fwd,
                Flow {
                    kind,
                    c,
                    s: Dir::default(),
                    bad: None,
                    passed: false,
                    last: now,
                },
            );
            return Decision::Accept;
        }
        let (key, from_client) = if self.flows.contains_key(&fwd) {
            (fwd, true)
        } else if self.flows.contains_key(&rev) {
            (rev, false)
        } else {
            return Decision::Drop("-", "no state");
        };
        let Some(f) = self.flows.get_mut(&key) else {
            return Decision::Drop("-", "no state");
        };
        f.last = now;
        let kind = f.kind;
        if f.bad.is_some() {
            return Decision::Drop(kind.name(), "bad flow");
        }
        if flags & 4 != 0 {
            self.flows.remove(&key);
            return Decision::Accept;
        }
        if f.passed {
            return Decision::AcceptMark;
        }
        let dir = if from_client { &mut f.c } else { &mut f.s };
        if syn {
            dir.next = Some(seq.wrapping_add(1));
            return Decision::Accept;
        }
        if p.payload.is_empty() || dir.done {
            return Decision::Accept;
        }
        let Some(next) = dir.next else {
            return Decision::Drop(kind.name(), "no state");
        };
        let ahead = seq.wrapping_sub(next) as i32;
        if ahead > 0 {
            return Decision::Drop(kind.name(), "out of order");
        }
        let skip = ahead.unsigned_abs() as usize;
        if skip >= p.payload.len() {
            return Decision::Accept; // a retransmission of bytes already read
        }
        let data = &p.payload[skip..];
        if dir.buf.len() + data.len() > MAX_BUF {
            f.bad = Some("hello too long");
            return Decision::Drop(kind.name(), "bad content");
        }
        dir.buf.extend_from_slice(data);
        dir.next = Some(next.wrapping_add(data.len() as u32));
        let r = match (kind, from_client) {
            (Kind::Tls, true) => hello::client_hello(&dir.buf),
            (Kind::Tls, false) => hello::server_hello(&dir.buf),
            (Kind::Ssh, _) => hello::ssh_kexinit(&dir.buf),
            (_, true) => hello::plain_start(&dir.buf),
            (_, false) => Check::Ok, // plain flows are judged by the client's start
        };
        match r {
            Check::More => Decision::Accept,
            Check::Bad(why) => {
                f.bad = Some(why);
                Decision::Drop(kind.name(), "bad content")
            }
            Check::Ok => {
                dir.done = true;
                let both = match kind {
                    Kind::Plain => f.c.done,
                    _ => f.c.done && f.s.done,
                };
                if both {
                    f.passed = true;
                    *self.counts.entry("passed".into()).or_insert(0) += 1;
                    Decision::AcceptMark
                } else {
                    Decision::Accept
                }
            }
        }
    }

    // [@ANCHOR: hams_flow_inspect_decide_udp]
    fn udp(&mut self, p: &Pkt<'_>, now: Instant) -> Decision {
        if p.dport != 53 && p.sport != 53 {
            if p.dport == 8443 || p.sport == 8443 {
                // never marked: every datagram is looked at, so that class 3 never passes
                return self.quac.packet(
                    end(&p.src, p.sport),
                    end(&p.dst, p.dport),
                    p.sport,
                    p.dport,
                    p.payload,
                    now,
                    MAX_FLOWS,
                );
            }
            if p.dport != 8444 && p.sport != 8444 {
                return Decision::Drop("-", "unexpected port");
            }
            // never marked: every datagram of a long-lived broadcast flow is judged
            return match bcast::datagram(p.payload) {
                true => Decision::Accept,
                false => Decision::Drop("bcast", "bad content"),
            };
        }
        match hello::dns(p.payload) {
            Check::Ok => Decision::AcceptMark,
            Check::Bad(_) => Decision::Drop("dns", "bad content"),
            Check::More => Decision::Drop("dns", "bad content"),
        }
    }

    // [@ANCHOR: hams_flow_inspect_sweep]
    /// Forget flows that were not decided in time, and bad flows after their hold time.
    pub fn sweep(&mut self, now: Instant) {
        self.quac.sweep(now, UNDECIDED_SECS);
        self.flows.retain(|_, f| {
            let limit = if f.bad.is_some() {
                BAD_SECS
            } else if f.passed {
                PASSED_SECS
            } else {
                UNDECIDED_SECS
            };
            now.duration_since(f.last) < Duration::from_secs(limit)
        });
    }

    // [@ANCHOR: hams_flow_inspect_describe]
    /// `src:port > dst:port` of an IP packet, for the log.
    pub fn describe(ip: &[u8]) -> String {
        match parse(ip) {
            Ok(p) => format!(
                "{} {} > {} {}",
                addr(&p.src),
                p.sport,
                addr(&p.dst),
                p.dport
            ),
            Err(why) => format!("({why})"),
        }
    }

    /// The number of flows followed.
    pub fn flows(&self) -> usize {
        self.flows.len() + self.quac.len()
    }
}

// [@ANCHOR: hams_flow_inspect_end]
/// One end of a UDP flow as bytes: family, address, port.
fn end(a: &Addr, port: u16) -> [u8; 19] {
    let mut e = [0u8; 19];
    e[0] = a.0;
    e[1..17].copy_from_slice(&a.1);
    e[17..].copy_from_slice(&port.to_be_bytes());
    e
}

// [@ANCHOR: hams_flow_inspect_addr_text]
fn addr(a: &Addr) -> String {
    if a.0 == 4 {
        std::net::Ipv4Addr::new(a.1[0], a.1[1], a.1[2], a.1[3]).to_string()
    } else {
        std::net::Ipv6Addr::from(a.1).to_string()
    }
}
