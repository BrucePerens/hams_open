//! What may be on UDP 8443, the QUAC port (HAM-0023, HAM-0029): hellos, readable data packets, and never a class 3 packet.
//!
//! A direction of a flow is admitted by its hello. A flow that began without one (a connection that changed address, or one the
//! inspector forgot) is admitted by its first data packets: they must have a readable type, frames that parse to the last byte,
//! small packet numbers that increase, and, toward the server, one connection identifier. Encrypted QUIC version 1 short-header
//! packets do not: their identifier and number bytes are either constant or random.
use crate::flow::Decision;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const VERSION: u32 = 0x4841_4d33;
/// The data packet types: from the server, and to the server (which carries the connection identifier).
const DATA: u8 = 0x40;
const DATA_TO_SERVER: u8 = 0x42;
/// How many qualifying data packets admit a direction that had no hello.
pub const ADMIT_PACKETS: u8 = 2;
/// A packet number above this does not admit a flow (16 million packets on one connection).
pub const MAX_FIRST_NUMBER: u32 = (1 << 24) - 1;
/// Packet numbers must rise, by at most this much (the receiver's window, HAM-0029 3.2).
pub const MAX_STEP: u32 = 1024;
/// An admitted flow is forgotten after this long without a packet.
pub const ADMITTED_SECS: u64 = 600;

// [@ANCHOR: hams_flow_inspect_quac_direction]
/// One direction of a flow that has not been admitted by a hello.
#[derive(Default, Clone, Copy)]
struct Dir {
    admitted: bool,
    seen: u8,
    last_number: u32,
}

// [@ANCHOR: hams_flow_inspect_quac_flow]
struct Flow {
    to_server: Dir,
    from_server: Dir,
    id: Option<[u8; 4]>,
    bad: bool,
    last: Instant,
}

// [@ANCHOR: hams_flow_inspect_quac_key]
/// (client address and port, server address and port), in the caller's byte form.
pub type Key = ([u8; 19], [u8; 19]);

// [@ANCHOR: hams_flow_inspect_quac_table]
/// The UDP 8443 flows being followed.
#[derive(Default)]
pub struct Table {
    flows: HashMap<Key, Flow>,
}

// [@ANCHOR: hams_flow_inspect_quac_cursor]
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    // [@ANCHOR: hams_flow_inspect_quac_take]
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.0.get(..n)?;
        self.0 = &self.0[n..];
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    // [@ANCHOR: hams_flow_inspect_quac_varint]
    /// A QUIC variable-length integer (RFC 9000 section 16).
    fn varint(&mut self) -> Option<u64> {
        let first = self.u8()?;
        let mut v = u64::from(first & 0x3f);
        for _ in 1..(1usize << (first >> 6)) {
            v = (v << 8) | u64::from(self.u8()?);
        }
        Some(v)
    }
    fn skip(&mut self, n: u64) -> Option<()> {
        self.take(usize::try_from(n).ok()?).map(|_| ())
    }
    // [@ANCHOR: hams_flow_inspect_quac_varints]
    fn varints(&mut self, n: u64) -> Option<()> {
        for _ in 0..n {
            self.varint()?;
        }
        Some(())
    }
}

// [@ANCHOR: hams_flow_inspect_quac_frames]
/// Whether `b` is one or more whole frames of HAM-0029 section 3.3 and nothing else.
pub fn frames(b: &[u8]) -> bool {
    fn one(c: &mut Cursor<'_>) -> Option<()> {
        match c.u8()? {
            0x01 => Some(()),
            // ACK: largest, delay, range count, first range, then gap and length for each range
            0x02 => {
                c.varints(2)?;
                let n = c.varint()?;
                c.varint()?;
                c.varints(n.checked_mul(2)?)
            }
            0x04 => c.varints(3),
            0x05 => c.varints(2),
            t @ 0x08..=0x0f => {
                c.varint()?;
                if t & 4 != 0 {
                    c.varint()?;
                }
                let n = if t & 2 != 0 {
                    c.varint()?
                } else {
                    c.0.len() as u64
                };
                c.skip(n)
            }
            0x1a | 0x1b => c.skip(8),
            0x20 => c.skip(1),
            0x21 => {
                c.varint()?;
                let n = c.varint()?;
                c.varints(n)
            }
            0x22 => c.skip(10),
            0x30 => c.skip(c.0.len() as u64),
            0x31 => {
                let n = c.varint()?;
                c.skip(n)
            }
            _ => None,
        }
    }
    let mut c = Cursor(b);
    while !c.0.is_empty() {
        if one(&mut c).is_none() {
            return false;
        }
    }
    !b.is_empty()
}

// [@ANCHOR: hams_flow_inspect_quac_hello]
/// Whether `p` is a well-formed hello packet (HAM-0029 3.1) of this version.
fn hello(p: &[u8]) -> bool {
    let parse = || {
        let mut c = Cursor(p);
        c.u8()?;
        if c.u32()? != VERSION {
            return None;
        }
        for _ in 0..2 {
            let n = c.u8()?;
            c.skip(n.into())?;
        }
        let offset = c.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))?;
        let total = c.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))?;
        (total <= 16384 && usize::from(offset) + c.0.len() <= usize::from(total)).then_some(())
    };
    parse().is_some()
}

// [@ANCHOR: hams_flow_inspect_quac_data]
/// The identifier (toward the server), the packet number, and whether the frames parse. The last 8 bytes are the tag.
fn data(p: &[u8]) -> Option<(Option<[u8; 4]>, u32)> {
    let mut c = Cursor(p.get(..p.len().checked_sub(8)?)?);
    let id = if c.u8()? == DATA_TO_SERVER {
        let s = c.take(4)?;
        Some([s[0], s[1], s[2], s[3]])
    } else {
        None
    };
    let number = c.u32()?;
    frames(c.0).then_some((id, number))
}

impl Table {
    /// The decision for one datagram whose source or destination port is `port` (8443).
    /// `src` and `dst` are the address and port of each end.
    // [@ANCHOR: hams_flow_inspect_quac_packet]
    #[allow(clippy::too_many_arguments)]
    pub fn packet(
        &mut self,
        src: [u8; 19],
        dst: [u8; 19],
        sport: u16,
        dport: u16,
        p: &[u8],
        now: Instant,
        max_flows: usize,
    ) -> Decision {
        let drop = |cause| Decision::Drop("quac", cause);
        let Some(&ty) = p.first() else {
            return drop("bad content");
        };
        // the type byte says which way the packet goes; that end has to be on the port
        let (to_server, is_hello) = match ty {
            0x41 | 0x43 => return drop("class 3"),
            0xC0 | 0xC5 => (true, true),
            0xC1 | 0xC6 => (false, true),
            DATA_TO_SERVER => (true, false),
            DATA => (false, false),
            _ => return drop("bad content"),
        };
        if (to_server && dport != 8443) || (!to_server && sport != 8443) {
            return drop("bad content");
        }
        let key = if to_server { (src, dst) } else { (dst, src) };
        let full = self.flows.len() >= max_flows && !self.flows.contains_key(&key);
        let parsed = if is_hello {
            hello(p).then_some((None, 0))
        } else {
            data(p)
        };
        if full {
            return drop("table full");
        }
        let admitted = self.flows.get(&key).is_some_and(|f| {
            if to_server {
                f.to_server.admitted
            } else {
                f.from_server.admitted
            }
        });
        // an admitted direction is not read again; only the class 3 types above are refused
        if admitted && !is_hello {
            if let Some(f) = self.flows.get_mut(&key) {
                f.last = now;
            }
            return Decision::Accept;
        }
        let Some((id, number)) = parsed else {
            // not yet admitted and not QUAC: nothing more passes unless a hello arrives
            if let Some(f) = self.flows.get_mut(&key) {
                f.bad = true;
                f.last = now;
            } else {
                self.flows.insert(key, Flow::new(true, now));
            }
            return drop("bad content");
        };
        let f = self
            .flows
            .entry(key)
            .or_insert_with(|| Flow::new(false, now));
        f.last = now;
        if is_hello {
            f.bad = false;
            let d = if to_server {
                &mut f.to_server
            } else {
                &mut f.from_server
            };
            d.admitted = true;
            return Decision::Accept;
        }
        if f.bad {
            return drop("bad flow");
        }
        if id.is_some() {
            if f.id.is_some() && f.id != id {
                f.bad = true;
                return drop("bad content");
            }
            f.id = id;
        }
        let d = if to_server {
            &mut f.to_server
        } else {
            &mut f.from_server
        };
        let step = number.wrapping_sub(d.last_number);
        if number > MAX_FIRST_NUMBER || (d.seen > 0 && !(1..=MAX_STEP).contains(&step)) {
            return drop("out of order");
        }
        d.seen += 1;
        d.last_number = number;
        d.admitted = d.seen >= ADMIT_PACKETS;
        Decision::Accept
    }

    // [@ANCHOR: hams_flow_inspect_quac_sweep]
    /// Forget idle flows: admitted ones after [`ADMITTED_SECS`], the others after `short_secs`.
    pub fn sweep(&mut self, now: Instant, short_secs: u64) {
        self.flows.retain(|_, f| {
            let admitted = !f.bad && (f.to_server.admitted || f.from_server.admitted);
            let limit = if admitted { ADMITTED_SECS } else { short_secs };
            now.duration_since(f.last) < Duration::from_secs(limit)
        });
    }

    /// The number of flows followed.
    pub fn len(&self) -> usize {
        self.flows.len()
    }

    /// Whether no flow is followed.
    pub fn is_empty(&self) -> bool {
        self.flows.is_empty()
    }
}

impl Flow {
    fn new(bad: bool, now: Instant) -> Flow {
        Flow {
            to_server: Dir::default(),
            from_server: Dir::default(),
            id: None,
            bad,
            last: now,
        }
    }
}
