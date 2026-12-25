//! Measurement only (PR not for merge): the real ham_quac stack on a simulated half-duplex band, against the plain HTTP/TCP fetch
//! (`vs_tcp/tcp_band.py`, same band rules) and against hams_net_bcast's UDP datagrams (modelled). Run:
//! `cargo test --release --test vs_bcast -- --nocapture`. No radio.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]
mod common;
use common::*;
use ham_quac::band::{CLIENT_ADDR, SERVER_ADDR};
use ham_quac::peer::{ClientConn, Event, Pending, Server};
use hams_net_bcast::flood::{encode_frame, Wire};
use hams_net_bcast::{Message, FORMAT_ZSTD};
use std::collections::VecDeque;

/// IPv4 + UDP header bytes of every datagram.
const IP_UDP: usize = 28;
/// Milliseconds to turn the channel round (PTT, TXDELAY, carrier detect), charged whenever the other end keys up.
const TURN_MS: u64 = 300;
const RATES: [u32; 3] = [300, 1200, 9600];
const SEEDS: u64 = 21;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn lost(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// The two ends of one QUAC connection on the band. One end transmits a flight at a time, so nothing collides; two timers that
/// expire together are counted and their flights sent one after the other.
struct Link {
    w: World,
    server: Server,
    bps: u32,
    now: u64,
    loss: u64,
    rng: Rng,
    air: VecDeque<(bool, Vec<Vec<u8>>)>,
    pending: Option<Pending>,
    conn: Option<Box<ClientConn>>,
    bytes: usize,
    turns: usize,
    collisions: usize,
    last_up: Option<bool>,
}

fn http_response(len: usize) -> Vec<u8> {
    let mut r = format!(
        "HTTP/1.1 200 OK\r\nServer: nginx\r\nDate: Fri, 25 Dec 2026 00:00:00 GMT\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    )
    .into_bytes();
    r.extend((0..len).map(|i| (i % 251) as u8));
    r
}

const GET_FILE: &[u8] = b"GET /bcast/000102030405060708090a0b0c0d0e0f/42 HTTP/1.1\r\nHost: www.ham\r\nUser-Agent: curl/8.0.0\r\nAccept: */*\r\n\r\n";

impl Link {
    fn new(bps: u32, loss: u64, seed: u64, body: usize) -> Link {
        let mut w = world();
        let mut server = Server::new(
            w.sid.clone(),
            w.pki.trust(),
            &[SERVER_NAME],
            NOW - 86400,
            move |req| {
                if req.starts_with(b"GET") {
                    http_response(body)
                } else {
                    b"ok".to_vec()
                }
            },
        );
        server.link_bps = bps;
        w.client.link_bps = bps;
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed + 1).wrapping_mul(0x2545_f491_4f6c_dd1d));
        for _ in 0..16 {
            rng.next();
        }
        Link {
            w,
            server,
            bps,
            now: 0,
            loss,
            rng,
            air: VecDeque::new(),
            pending: None,
            conn: None,
            bytes: 0,
            turns: 0,
            collisions: 0,
            last_up: None,
        }
    }

    fn up(&mut self, p: Vec<Vec<u8>>) {
        if !p.is_empty() {
            self.air.push_back((true, p));
        }
    }

    fn down(&mut self, p: Vec<Vec<u8>>) {
        if !p.is_empty() {
            self.air.push_back((false, p));
        }
    }

    fn transmit(&mut self) -> bool {
        let Some((up, packets)) = self.air.pop_front() else {
            return false;
        };
        if self.last_up.is_some_and(|l| l != up) {
            self.turns += 1;
            self.now += TURN_MS;
        }
        self.last_up = Some(up);
        let mut arrived = Vec::new();
        for p in packets {
            let n = p.len() + IP_UDP;
            self.bytes += n;
            self.now += n as u64 * 8000 / u64::from(self.bps);
            if !self.rng.lost(self.loss) {
                arrived.push(p);
            }
        }
        if up {
            self.server.carrier();
        } else {
            if let Some(p) = self.pending.as_mut() {
                p.carrier();
            }
            if let Some(c) = self.conn.as_mut() {
                c.carrier();
            }
        }
        for p in arrived {
            if up {
                let (_, d) = self.server.handle_routed(CLIENT_ADDR, &p, NOW);
                self.down(d);
            } else if p[0] == 0x40 {
                if let Some(c) = self.conn.as_mut() {
                    let u = c.on_data(SERVER_ADDR, &p).unwrap_or_default();
                    self.up(u);
                }
            } else if let Some(pending) = self.pending.as_mut() {
                match self.w.client.on_packet(pending, &p, NOW) {
                    Event::Established(c) => {
                        self.conn = Some(c);
                        self.pending = None;
                    }
                    Event::Resend(p) => self.up(p),
                    _ => {}
                }
            }
        }
        self.tick();
        true
    }

    fn tick(&mut self) {
        let up_waiting = self.air.iter().any(|a| a.0);
        let down_waiting = self.air.iter().any(|a| !a.0);
        let mut spoke = 0;
        let now = self.now;
        if let Some(p) = self
            .pending
            .as_mut()
            .filter(|_| !up_waiting)
            .and_then(|p| p.poll(now))
        {
            spoke += 1;
            self.up(p);
        }
        let u = self
            .conn
            .as_mut()
            .filter(|_| !up_waiting)
            .map(|c| c.poll(now))
            .unwrap_or_default();
        if !u.is_empty() {
            spoke += 1;
            self.up(u);
        }
        let d = if down_waiting {
            Vec::new()
        } else {
            self.server.poll(now)
        };
        if !d.is_empty() {
            spoke += 1;
            for (_, p) in d {
                self.down(p);
            }
        }
        if spoke > 1 {
            self.collisions += 1;
        }
    }

    fn step(&mut self) -> bool {
        if self.transmit() {
            return true;
        }
        let next = [
            self.pending.as_ref().and_then(Pending::deadline),
            self.conn.as_ref().and_then(|c| c.deadline()),
            self.server.deadline(),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(next) = next else { return false };
        self.now = self.now.max(next);
        self.tick();
        true
    }

    fn open(&mut self, request: &[u8]) {
        let (p, packets) = self.w.client.open(SERVER_NAME, request, NOW);
        self.pending = Some(p);
        self.conn = None;
        self.up(packets);
    }

    /// Run until the response on `stream` is whole and the air is quiet. Returns the time it was whole.
    fn finish(&mut self, stream: u64) -> Option<u64> {
        let mut whole = None;
        for _ in 0..20_000 {
            if whole.is_none()
                && self
                    .conn
                    .as_ref()
                    .is_some_and(|c| c.response(stream).is_some())
            {
                whole = Some(self.now);
            }
            if whole.is_some() {
                if !self.transmit() {
                    break;
                }
            } else if !self.step() {
                break;
            }
        }
        whole
    }

    fn reset(&mut self) {
        self.now = 0;
        self.bytes = 0;
        self.turns = 0;
        self.collisions = 0;
        self.last_up = None;
        self.air.clear();
    }

    /// A first contact with tickets on and no loss, so that the next hello is a resumed one.
    fn warm(&mut self) {
        let loss = std::mem::replace(&mut self.loss, 0);
        self.server.ticket_minutes = 10_080;
        let body = b"GET /x HTTP/1.1\r\n\r\n";
        self.open(body);
        assert!(self.finish(0).is_some());
        let c = self.conn.take().unwrap();
        self.w.client.keep_ticket(&c, NOW);
        self.loss = loss;
        self.reset();
    }
}

#[derive(Clone, Copy)]
struct M {
    airtime: f64,
    turns: f64,
    time: f64,
}

fn measure(l: &Link, whole: u64) -> M {
    M {
        airtime: l.bytes as f64 * 8.0 / f64::from(l.bps),
        turns: l.turns as f64,
        time: whole as f64 / 1000.0,
    }
}

fn median(v: &[M]) -> M {
    let f = |g: fn(&M) -> f64| {
        let mut x: Vec<f64> = v.iter().map(g).collect();
        x.sort_by(f64::total_cmp);
        x[x.len() / 2]
    };
    M {
        airtime: f(|m| m.airtime),
        turns: f(|m| m.turns),
        time: f(|m| m.time),
    }
}

fn row(name: String, bps: u32, loss: u64, m: M, failed: usize) {
    println!(
        "| {name} | {bps} | {loss}% | {:.1} | {:.0} | {:.1} | {failed} |",
        m.airtime, m.turns, m.time
    );
}

/// One fetch: `None` when QUAC gave up.
fn fetch(bps: u32, loss: u64, seed: u64, body: usize, resumed: bool) -> Option<M> {
    let mut l = Link::new(bps, loss, seed, body);
    if resumed {
        l.warm();
    }
    l.open(GET_FILE);
    let whole = l.finish(0)?;
    assert_eq!(
        l.conn.as_ref().unwrap().response(0).unwrap(),
        http_response(body)
    );
    Some(measure(&l, whole))
}

/// One pushed delta to one neighbour over QUAC: `how` 0 cold, 1 resumed, 2 an already open connection.
fn push(bps: u32, loss: u64, seed: u64, delta: &[u8], how: u8) -> Option<M> {
    let mut l = Link::new(bps, loss, seed, 0);
    let mut req = b"POST /bcast HTTP/1.1\r\n\r\n".to_vec();
    req.extend_from_slice(delta);
    let stream = match how {
        0 => {
            l.open(&req);
            0
        }
        1 => {
            l.warm();
            l.open(&req);
            0
        }
        _ => {
            let loss = std::mem::replace(&mut l.loss, 0);
            l.open(b"GET /x HTTP/1.1\r\n\r\n");
            l.finish(0)?;
            l.loss = loss;
            l.reset();
            let (id, p) = l.conn.as_mut().unwrap().send_request(&req);
            l.up(p);
            id
        }
    };
    // a POST stays out of a resumed hello and a fresh server acts on none: send it on the connection once it is open
    let mut sent = how == 2;
    let mut id = stream;
    for _ in 0..2000 {
        if l.conn.as_ref().is_some_and(|c| c.response(id).is_some()) {
            let whole = l.now;
            while l.transmit() {}
            return Some(measure(&l, whole));
        }
        if !sent && l.air.is_empty() && l.conn.is_some() {
            sent = true;
            let (n, p) = l.conn.as_mut().unwrap().send_request(&req);
            id = n;
            l.up(p);
            continue;
        }
        if !l.step() {
            break;
        }
    }
    None
}

fn delta_frame() -> Vec<u8> {
    // a hams.com/crl-identity delta: 150-byte zstd patch, 71-byte signature, no certificate chain
    let m = Message {
        channel: hams_net_bcast::channel_id("hams.com", "crl-identity"),
        namespace: "hams.com".into(),
        name: "crl-identity".into(),
        seq: 42,
        issued_at: NOW,
        pub_call: "K6BP".into(),
        file_sha256: [1; 32],
        delta_format: FORMAT_ZSTD,
        cert_fingerprint: [2; 32],
        payload: vec![3; 150],
        signature: vec![4; 71],
        chain: Vec::new(),
    };
    encode_frame("K6BP", &Wire::Push(m))
}

/// MODELLED: a delta sent once to each of `n` neighbours (`broadcast`: once for all of them), and the repair of each lost copy by
/// today's hello exchange: the neighbour's next 60 s hello, then list, get-head and push; any of the four lost costs another hello.
fn datagrams(bps: u32, loss: u64, seed: u64, n: usize, broadcast: bool) -> M {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed + 1).wrapping_mul(0x2545_f491_4f6c_dd1d));
    for _ in 0..16 {
        rng.next();
    }
    let push = delta_frame().len() + IP_UDP;
    let frame = |w: Wire| encode_frame("K6BP", &w).len() + IP_UDP;
    let id = [0u8; 16];
    let repair = [
        frame(Wire::Hello { root: [0; 32] }),
        frame(Wire::List {
            entries: vec![(id, 42)],
        }),
        frame(Wire::GetHead { channel: id }),
        push,
    ];
    let secs = |b: usize| b as f64 * 8.0 / f64::from(bps);
    let sends = if broadcast { 1 } else { n };
    let mut air = secs(push) * sends as f64;
    let mut missed = 0;
    let first: Vec<bool> = (0..sends).map(|_| rng.lost(loss)).collect();
    // every broadcast copy is received or lost by each neighbour on its own
    for i in 0..n {
        let lost = if broadcast {
            if i == 0 {
                first[0]
            } else {
                rng.lost(loss)
            }
        } else {
            first[i]
        };
        missed += usize::from(lost);
    }
    let (mut time, mut turns) = (air, 0.0);
    let mut latest = time;
    for _ in 0..missed {
        let mut at = air + (rng.next() % 60_000) as f64 / 1000.0;
        loop {
            let mut ok = true;
            for (k, b) in repair.iter().enumerate() {
                air += secs(*b);
                at += secs(*b) + TURN_MS as f64 / 1000.0;
                if k > 0 || turns > 0.0 {
                    turns += 1.0;
                }
                if rng.lost(loss) {
                    ok = false;
                    break;
                }
            }
            if ok {
                break;
            }
            at += 60.0;
        }
        latest = f64::max(latest, at);
    }
    time = latest;
    M {
        airtime: air,
        turns,
        time,
    }
}

// Tests [@ANCHOR: quac_flow_receive]
#[test]
fn measure_quac_and_datagrams() {
    println!(
        "frame: delta datagram {} bytes with IP/UDP",
        delta_frame().len() + IP_UDP
    );
    println!("\n| case | bit/s | loss | airtime s | turnarounds | time s | failed |\n|---|---|---|---|---|---|---|");
    for bps in RATES {
        for loss in [0, 10] {
            let seeds = if loss == 0 { 1 } else { SEEDS };
            for body in [4096usize, 65536] {
                for resumed in [false, true] {
                    let got: Vec<Option<M>> = (0..seeds)
                        .map(|s| fetch(bps, loss, s, body, resumed))
                        .collect();
                    let ok: Vec<M> = got.iter().flatten().copied().collect();
                    let name = format!(
                        "QUAC fetch {} KB {}",
                        body / 1024,
                        if resumed { "resumed" } else { "cold" }
                    );
                    row(name, bps, loss, median(&ok), got.len() - ok.len());
                }
            }
            let delta = delta_frame();
            for n in [1usize, 5] {
                for (how, label) in [(0u8, "cold"), (1, "resumed"), (2, "open conn")] {
                    let mut all = Vec::new();
                    let mut failed = 0;
                    for s in 0..seeds {
                        let mut sum = M {
                            airtime: 0.0,
                            turns: 0.0,
                            time: 0.0,
                        };
                        for k in 0..n as u64 {
                            match push(bps, loss, s * 100 + k, &delta, how) {
                                Some(m) => {
                                    sum.airtime += m.airtime;
                                    sum.turns += m.turns;
                                    sum.time += m.time;
                                }
                                None => failed += 1,
                            }
                        }
                        all.push(sum);
                    }
                    let avg = |g: fn(&M) -> f64| all.iter().map(g).sum::<f64>() / all.len() as f64;
                    let m = M {
                        airtime: avg(|m| m.airtime),
                        turns: avg(|m| m.turns),
                        time: avg(|m| m.time),
                    };
                    row(
                        format!("QUAC push x{n} {label} (mean)"),
                        bps,
                        loss,
                        m,
                        failed,
                    );
                }
                for (b, label) in [
                    (false, "UDP unicast today (modelled)"),
                    (true, "one broadcast (modelled)"),
                ] {
                    let v: Vec<M> = (0..2001).map(|s| datagrams(bps, loss, s, n, b)).collect();
                    let mean = |g: fn(&M) -> f64| v.iter().map(g).sum::<f64>() / v.len() as f64;
                    let m = M {
                        airtime: mean(|m| m.airtime),
                        turns: mean(|m| m.turns),
                        time: mean(|m| m.time),
                    };
                    row(format!("{label} x{n} (mean)"), bps, loss, m, 0);
                }
            }
        }
    }
}
