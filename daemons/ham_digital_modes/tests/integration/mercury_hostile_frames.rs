// SPDX-License-Identifier: AGPL-3.0-or-later
//! Two Mercury sessions talking over a simulated half-duplex channel. A clean channel must connect and deliver; a hostile
//! one that flips bits in frames, cuts them short, extends them, replaces them with noise and reports a random seeded flag,
//! mode, age and SNR must never make either session panic (overflow checks are on in test builds). The seeds are fixed and
//! few so it runs in seconds; a wide hunt: `HOSTILE_SEEDS=4000 cargo test --release --test integration mercury_hostile_frames`.
#![allow(clippy::expect_used)]

use ham_digital_modes::mercury::arq::Mode;
use ham_digital_modes::mercury::session::{Act, Host, Session, Settings, TxFrame};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const CALLS: [&str; 2] = ["K6TEST", "W1AW"];
const MODES: [Mode; 6] = [
    Mode::Mfsk,
    Mode::MfskN32,
    Mode::Datac16,
    Mode::Datac3,
    Mode::Datac1,
    Mode::Qam16c2,
];

enum Ev {
    Time(usize),
    Frame(usize, TxFrame),
    Pattern(usize, u8),
    Done(usize),
    Write(usize, Vec<u8>),
}

/// A small seeded generator (splitmix64) so every run of a seed is the same.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

struct Net {
    s: [Session; 2],
    q: BinaryHeap<Reverse<(u64, u64, usize)>>,
    evs: Vec<Option<Ev>>,
    sched: [Option<u64>; 2],
    /// `None`: a clean channel.
    hostile: Option<Rng>,
    rx: [Vec<u8>; 2],
    connected: [u32; 2],
}

impl Net {
    fn new(seed: Option<u64>) -> Net {
        let mk = |i: usize| {
            let mut s = Session::new(0x9E37_79B9_7F4A_7C15 ^ (i as u64 * 977));
            s.set(Settings {
                mycall: CALLS[i].into(),
                secondary: Vec::new(),
                listen: true,
                retries: 0,
                bw: 0,
            });
            s
        };
        Net {
            s: [mk(0), mk(1)],
            q: BinaryHeap::new(),
            evs: Vec::new(),
            sched: [None; 2],
            hostile: seed.map(|s| Rng(s.wrapping_mul(0x2545_F491_4F6C_DD1D))),
            rx: [Vec::new(), Vec::new()],
            connected: [0; 2],
        }
    }

    fn push(&mut self, t: u64, e: Ev) {
        self.evs.push(Some(e));
        self.q
            .push(Reverse((t, self.evs.len() as u64, self.evs.len() - 1)));
    }

    /// Collects what session `i` wants to send and tell its host, and arms its next deadline.
    fn after(&mut self, t: u64, i: usize) {
        let (acts, host) = self.s[i].take();
        for a in acts {
            match a {
                Act::Tx(frames) => {
                    let mut pos = t + 110;
                    for (j, f) in frames.into_iter().enumerate() {
                        if j > 0 {
                            pos += f.gap_ms as u64;
                        }
                        let end = pos + f.mode.air_ms();
                        self.push(end + 300, Ev::Frame(1 - i, f));
                        pos = end;
                    }
                    self.push(pos + 200, Ev::Done(i));
                }
                Act::Pattern(k) => {
                    let end = t + 110 + 640;
                    self.push(end + 240, Ev::Pattern(1 - i, k));
                    self.push(end + 200, Ev::Done(i));
                }
            }
        }
        for h in host {
            match h {
                Host::Rx(b) => self.rx[i].extend(b),
                Host::Connected { .. } => self.connected[i] += 1,
                _ => {}
            }
        }
        let n = self.s[i].next_deadline();
        if n != self.sched[i] {
            self.sched[i] = n;
            if let Some(d) = n {
                self.push(d.max(t), Ev::Time(i));
            }
        }
    }

    /// Hands a frame to session `s`: as sent on a clean channel, or damaged and misreported on a hostile one.
    fn deliver(&mut self, t: u64, s: usize, f: TxFrame) {
        let seeded = f.seed != 0 && f.seed == self.s[s].seed();
        let Some(rng) = self.hostile.as_mut() else {
            let hears =
                f.mode == Mode::Datac16 || f.mode.is_mfsk() || f.mode == self.s[s].listen_mode();
            if (f.seed == 0 || seeded) && hears {
                self.s[s].on_frame(t, &f.bytes, 300, seeded, f.mode, 0.0);
            }
            return;
        };
        let mut bytes = f.bytes;
        let (mut seeded, mut mode) = (seeded, f.mode);
        match rng.below(8) {
            0 | 1 => {
                for _ in 0..=rng.below(4) {
                    if !bytes.is_empty() {
                        let at = rng.below(bytes.len());
                        bytes[at] ^= 1 << rng.below(8);
                    }
                }
            }
            2 => bytes.truncate(rng.below(bytes.len() + 1)),
            3 => bytes.extend((0..rng.below(120)).map(|_| rng.next() as u8)),
            4 => bytes = (0..rng.below(200)).map(|_| rng.next() as u8).collect(),
            _ => {}
        }
        if rng.below(4) == 0 {
            seeded = rng.below(2) == 0;
            mode = MODES[rng.below(MODES.len())];
        }
        let snr = [0.0, -30.0, 12.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY][rng.below(6)];
        let age = [0, 300, u64::MAX, rng.next()][rng.below(4)];
        self.s[s].on_frame(t, &bytes, age, seeded, mode, snr);
    }

    /// Runs the event queue up to `until` ms of simulated time.
    fn run(&mut self, until: u64) {
        let mut steps = 0u32;
        while let Some(Reverse((t, _, i))) = self.q.pop() {
            steps += 1;
            assert!(steps < 500_000, "the sessions never settle: a busy loop");
            if t > until {
                return;
            }
            let ev = self.evs[i].take().expect("event");
            match ev {
                Ev::Time(s) => self.s[s].tick(t),
                Ev::Frame(s, f) => self.deliver(t, s, f),
                Ev::Pattern(s, k) => {
                    if self.s[s].expect_pattern() {
                        self.s[s].on_pattern(t, k);
                    }
                }
                Ev::Done(s) => self.s[s].on_tx_done(t),
                Ev::Write(s, b) => self.s[s].app_write(t, &b),
            }
            self.after(t, 0);
            self.after(t, 1);
        }
    }
}

fn payload(n: usize) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(1))
        .collect()
}

fn session(seed: Option<u64>) -> Net {
    let mut n = Net::new(seed);
    n.s[0].connect(0, "W1AW");
    n.after(0, 0);
    n.push(60_000, Ev::Write(0, payload(150)));
    n
}

// Tests [@ANCHOR: mercury_session_on_frame]
// Tests [@ANCHOR: mercury_session_on_pattern]
// Tests [@ANCHOR: mercury_session_tick]
#[test]
fn a_clean_channel_connects_and_delivers() {
    let mut n = session(None);
    n.run(600_000);
    assert_eq!(n.connected, [1, 1]);
    assert_eq!(n.rx[1], payload(150));
}

// Tests [@ANCHOR: mercury_session_on_frame]
// Tests [@ANCHOR: mercury_session_on_session_frame]
// Tests [@ANCHOR: mercury_session_on_car_frame]
#[test]
fn damaged_and_misreported_frames_never_panic_a_session() {
    let seeds: u64 = std::env::var("HOSTILE_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    for seed in 0..seeds {
        let mut n = session(Some(seed));
        n.run(300_000);
    }
}
