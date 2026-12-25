//! Lost packets (HAM-0029 section 7) on a simulated half-duplex band with a clock: transfers both ways through repeated moves of
//! either end, with packets lost, and the timers that recover them. No radio.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]
mod common;
use common::*;
use ham_quac::band::{Band, CLIENT_ADDR, SERVER_ADDR};
use ham_quac::peer::{ClientConn, Event, Pending, Server};
use ham_quac::recovery::{flight_packets, idle_ms, quiet_ms};
use std::collections::VecDeque;

/// Which packets are lost.
enum Loss {
    None,
    /// Each with this chance in a hundred, from a seeded generator.
    Random {
        percent: u64,
        state: u64,
    },
    /// The packets with these numbers in the order sent, both directions counted together.
    These(Vec<usize>),
}

impl Loss {
    fn drops(&mut self, n: usize) -> bool {
        match self {
            Loss::None => false,
            Loss::Random { percent, state } => {
                *state ^= *state << 13;
                *state ^= *state >> 7;
                *state ^= *state << 17;
                *state % 100 < *percent
            }
            Loss::These(v) => v.contains(&n),
        }
    }
}

struct Air {
    up: bool,
    from: u64,
    to: u64,
    packets: Vec<Vec<u8>>,
}

struct Link {
    w: World,
    server: Server,
    bps: u32,
    now: u64,
    loss: Loss,
    client_addr: u64,
    server_addr: u64,
    air: VecDeque<Air>,
    pending: Option<Pending>,
    conn: Option<Box<ClientConn>>,
    sent: usize,
    lost: usize,
    bytes: usize,
    /// Both ends had something to transmit at the same moment.
    collisions: usize,
    /// The most packets and bytes of one flight.
    largest_flight: usize,
}

const BODY: usize = 20_000;

/// The response: the request, then filler that differs from place to place, `len` bytes in all.
fn answer(request: &[u8], len: usize) -> Vec<u8> {
    let mut r = request.to_vec();
    r.extend((r.len()..len).map(|i| (i % 253) as u8));
    r
}

impl Link {
    fn new(bps: u32, loss: Loss, body: usize) -> Link {
        let mut w = world();
        let mut server = Server::new(
            w.sid.clone(),
            w.pki.trust(),
            &[SERVER_NAME],
            NOW - 86400,
            move |req| answer(req, body),
        );
        server.link_bps = bps;
        w.client.link_bps = bps;
        Link {
            w,
            server,
            bps,
            now: 0,
            loss,
            client_addr: CLIENT_ADDR,
            server_addr: SERVER_ADDR,
            air: VecDeque::new(),
            pending: None,
            conn: None,
            sent: 0,
            lost: 0,
            bytes: 0,
            collisions: 0,
            largest_flight: 0,
        }
    }

    fn up(&mut self, packets: Vec<Vec<u8>>) {
        if !packets.is_empty() {
            let (from, to) = (self.client_addr, self.server_addr);
            self.air.push_back(Air {
                up: true,
                from,
                to,
                packets,
            });
        }
    }

    fn down(&mut self, to: u64, packets: Vec<Vec<u8>>) {
        if !packets.is_empty() {
            let from = self.server_addr;
            self.air.push_back(Air {
                up: false,
                from,
                to,
                packets,
            });
        }
    }

    fn open(&mut self, request: &[u8]) {
        let (p, packets) = self.w.client.open(SERVER_NAME, request, NOW);
        self.pending = Some(p);
        self.up(packets);
    }

    /// Put the oldest waiting flight on the air and deliver what survives it; returns false when nothing is waiting.
    fn transmit(&mut self) -> bool {
        let Some(air) = self.air.pop_front() else {
            return false;
        };
        self.largest_flight = self.largest_flight.max(air.packets.len());
        let mut arrived = Vec::new();
        for p in air.packets {
            assert!(p.len() <= 1200);
            self.sent += 1;
            self.bytes += p.len();
            self.now += p.len() as u64 * 8000 / u64::from(self.bps);
            // a packet sent to an address the other end has left is gone
            let here = if air.up {
                self.server_addr
            } else {
                self.client_addr
            };
            if self.loss.drops(self.sent) || air.to != here {
                self.lost += 1;
            } else {
                arrived.push(p);
            }
        }
        // the end that is listening hears the transmission, whether or not it can read it
        if air.up {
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
            if air.up {
                let (to, d) = self.server.handle_routed(air.from, &p, NOW);
                self.down(to, d);
            } else if p[0] == 0x40 {
                if let Some(c) = self.conn.as_mut() {
                    let u = c.on_data(air.from, &p).unwrap_or_default();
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

    /// The timers of each end that has nothing left to put on the air: an end's quiet time starts when its flight has gone.
    fn tick(&mut self) {
        let mut spoke = 0;
        let up_waiting = self.air.iter().any(|a| a.up);
        let down_waiting = self.air.iter().any(|a| !a.up);
        if let Some(p) = self
            .pending
            .as_mut()
            .filter(|_| !up_waiting)
            .and_then(|p| p.poll(self.now))
        {
            spoke += 1;
            self.up(p);
        }
        let u = self
            .conn
            .as_mut()
            .filter(|_| !up_waiting)
            .map(|c| c.poll(self.now))
            .unwrap_or_default();
        if !u.is_empty() {
            spoke += 1;
            self.up(u);
        }
        let down = if down_waiting {
            Vec::new()
        } else {
            self.server.poll(self.now)
        };
        if !down.is_empty() {
            spoke += 1;
            for (to, d) in down {
                self.down(to, d);
            }
        }
        if spoke > 1 {
            self.collisions += 1;
        }
    }

    /// One step: a transmission, or the wait to the next timer. False when the link is at rest for good.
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

    fn done(&self, stream: u64) -> bool {
        self.conn
            .as_ref()
            .is_some_and(|c| c.response(stream).is_some())
    }

    /// Run until the response on `stream` is whole, calling `each` before every step.
    fn run(&mut self, stream: u64, mut each: impl FnMut(&mut Link, usize)) -> bool {
        for i in 0..4000 {
            if self.done(stream) {
                return true;
            }
            each(self, i);
            if !self.step() {
                return self.done(stream);
            }
        }
        false
    }

    fn client_moves(&mut self) {
        self.client_addr += 2;
        let p = self.conn.as_mut().map(|c| c.ping()).unwrap_or_default();
        self.up(p);
    }

    fn server_moves(&mut self) {
        self.server_addr += 2;
        for (to, d) in self.server.moved() {
            self.down(to, d);
        }
    }

    fn request(&mut self, request: &[u8]) -> u64 {
        let (id, p) = self.conn.as_mut().expect("open").send_request(request);
        self.up(p);
        id
    }
}

fn get(body: &[u8]) -> Vec<u8> {
    let mut r = b"GET /".to_vec();
    r.extend_from_slice(body);
    r.extend_from_slice(b" HTTP/1.1\r\n\r\n");
    r
}

/// A download in the hello and an upload after it, with a move of one end every `every` steps.
/// `None` when the connection (or the hello) gave up before both transfers were whole.
fn attempt(bps: u32, loss: Loss, body: usize, upload: usize, every: usize) -> (Link, usize, bool) {
    let mut link = Link::new(bps, loss, body);
    let first = get(b"page");
    link.open(&first);
    let mut moves = 0;
    let mut mover = |l: &mut Link, i: usize| {
        if every > 0 && i % every == every - 1 && l.conn.is_some() {
            moves += 1;
            if moves % 4 == 0 {
                l.server_moves();
            } else {
                l.client_moves();
            }
        }
    };
    if !link.run(0, &mut mover) {
        return (link, moves, false);
    }
    assert_eq!(
        link.conn.as_ref().unwrap().response(0).unwrap(),
        answer(&first, body)
    );
    if upload > 0 {
        let mut request = b"POST /log HTTP/1.1\r\n\r\n".to_vec();
        request.extend((0..upload).map(|i| (i % 241) as u8));
        let id = link.request(&request);
        if !link.run(id, &mut mover) {
            return (link, moves, false);
        }
        assert_eq!(
            link.conn.as_ref().unwrap().response(id).unwrap(),
            answer(&request, body.max(request.len()))
        );
    }
    (link, moves, true)
}

fn transfer(bps: u32, loss: Loss, body: usize, upload: usize, every: usize) -> (Link, usize) {
    let (link, moves, whole) = attempt(bps, loss, body, upload, every);
    assert!(
        whole,
        "{} of {} lost, {} s",
        link.lost,
        link.sent,
        link.now / 1000
    );
    (link, moves)
}

// Tests [@ANCHOR: quac_flow_receive]
// Tests [@ANCHOR: quac_flow_acked]
// Tests [@ANCHOR: quac_flow_lost]
// Tests [@ANCHOR: quac_flow_late_arrivals]
// Tests [@ANCHOR: quac_flow_control]
// Tests [@ANCHOR: quac_flow_seal]
// Tests [@ANCHOR: quac_pending_carrier]
// Tests [@ANCHOR: quac_client_conn_carrier]
// Tests [@ANCHOR: quac_server_carrier]
// Tests [@ANCHOR: quac_server_respond]
// Tests [@ANCHOR: quac_flow_awaiting_answer]
// Tests [@ANCHOR: quac_flow_requeue]
// Tests [@ANCHOR: quac_covers]
// Tests [@ANCHOR: quac_flow_answer]
// Tests [@ANCHOR: quac_flow_build]
// Tests [@ANCHOR: quac_flow_poll]
// Tests [@ANCHOR: quac_flow_ack_frame]
// Tests [@ANCHOR: quac_stream_add]
// Tests [@ANCHOR: quac_split_stream]
// Tests [@ANCHOR: quac_server_poll]
// Tests [@ANCHOR: quac_server_moved]
// Tests [@ANCHOR: quac_server_first_flight]
// Tests [@ANCHOR: quac_client_flow]
// Tests [@ANCHOR: quac_client_conn_poll]
// Tests [@ANCHOR: quac_pending_poll]
// Tests [@ANCHOR: quac_wire_put_ack]
// Tests [@ANCHOR: quac_wire_get_ack]
// Tests [@ANCHOR: quac_channel_ranges]
#[test]
fn transfers_both_ways_complete_through_repeated_moves_with_one_packet_in_ten_lost() {
    for seed in 1..=40u64 {
        let loss = Loss::Random {
            percent: 10,
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15),
        };
        let (link, moves) = transfer(9600, loss, 3 * BODY, 6000, 3);
        assert!(moves >= 3, "seed {seed}: {moves} moves");
        assert!(link.lost > 0, "seed {seed}");
        assert_eq!(link.collisions, 0, "seed {seed}");
    }
}

// Tests [@ANCHOR: quac_flow_poll]
#[test]
fn any_one_or_two_lost_packets_are_recovered() {
    let (clean, _) = transfer(9600, Loss::None, 5000, 3000, 0);
    let n = clean.sent;
    for a in 1..=n {
        for b in a..=n + 2 {
            let (link, _) = transfer(9600, Loss::These(vec![a, b]), 5000, 3000, 0);
            assert_eq!(link.collisions, 0, "lost {a} and {b}");
        }
    }
}

// Tests [@ANCHOR: quac_quiet_ms]
// Tests [@ANCHOR: quac_backoff_ms]
// Tests [@ANCHOR: quac_idle_ms]
// Tests [@ANCHOR: quac_flight_packets]
#[test]
fn the_timers_and_flights_follow_the_speed_and_a_loss_halves_the_flight() {
    assert_eq!(
        [quiet_ms(9600), quiet_ms(1200), quiet_ms(300)],
        [5000, 16_000, 64_000]
    );
    assert_eq!([idle_ms(9600), idle_ms(300)], [120_000, 256_000]);
    assert_eq!(
        [
            flight_packets(300),
            flight_packets(1200),
            flight_packets(9600)
        ],
        [1, 3, 16]
    );
    for bps in [1200, 9600] {
        let (link, _) = transfer(bps, Loss::None, BODY, 0, 0);
        assert!(
            link.largest_flight <= flight_packets(bps),
            "{bps}: {}",
            link.largest_flight
        );
    }
}

/// HAM-0029 section 14 test 12. With the values of sections 7.3 and 7.5 as written, a connection at 300 bits per second has time
/// for only one repeat before the idle timeout (quiet 64 s, a sender waits 128 s then 256 s, idle 256 s), so some runs end there.
/// Every run that ends, ends that way, and no run ever delivers wrong bytes.
#[test]
fn the_exchange_runs_at_300_bits_per_second_with_one_packet_in_ten_lost() {
    let mut whole = 0;
    for seed in 1..=100u64 {
        let loss = Loss::Random {
            percent: 10,
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15),
        };
        let (link, _, done) = attempt(300, loss, 3000, 1500, 0);
        assert_eq!(link.collisions, 0, "seed {seed}");
        if done {
            whole += 1;
        } else {
            assert!(link.now >= idle_ms(300), "seed {seed}: gave up early");
        }
    }
    println!("300 bps, 1 packet in 10 lost: {whole} of 100 exchanges whole");
    assert!(whole >= 60);
}

// Tests [@ANCHOR: quac_flow_poll]
#[test]
fn a_connection_that_hears_nothing_fails_at_the_idle_timeout() {
    let mut link = Link::new(9600, Loss::None, 100);
    link.open(&get(b"page"));
    assert!(link.run(0, |_, _| {}));
    link.loss = Loss::Random {
        percent: 100,
        state: 1,
    };
    let start = link.now;
    let id = link.request(&get(b"more"));
    assert!(!link.run(id, |_, _| {}));
    assert!(link.conn.as_ref().unwrap().is_dead());
    assert!(link.now - start >= 120_000);
}

/// The added airtime: what loss and moves cost over the same transfer without them, and what acknowledgements cost.
#[test]
fn measure_the_added_airtime() {
    for bps in [300u32, 1200, 9600] {
        let (body, upload) = match bps {
            300 => (3000, 1500),
            1200 => (BODY, 6000),
            _ => (3 * BODY, 6000),
        };
        for (name, percent, every) in [
            ("clean", 0, 0),
            ("moves", 0, 5),
            ("loss", 10, 0),
            ("both", 10, 5),
        ] {
            let (mut bytes, mut ms, mut runs) = (0u64, 0u64, 0u64);
            let mut moved = 0;
            for seed in 1..=10u64 {
                let loss = Loss::Random {
                    percent,
                    state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15),
                };
                let (link, moves, done) = attempt(bps, loss, body, upload, every);
                if done {
                    runs += 1;
                    bytes += link.bytes as u64;
                    ms += link.now;
                    moved += moves as u64;
                }
            }
            let runs = runs.max(1);
            let air = Band::airtime((bytes / runs) as usize, bps);
            println!(
                "{bps} bps {name}: {} bytes, {air:.1} s airtime, {} s elapsed, {} moves, {runs} whole",
                bytes / runs,
                ms / runs / 1000,
                moved / runs
            );
        }
    }
}
