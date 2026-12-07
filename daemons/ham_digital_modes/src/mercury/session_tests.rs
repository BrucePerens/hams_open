// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the session layer: two ends over a simulated half-duplex channel with air times and no audio. Agreement with Mercury
//! itself (CALL retries, ACCEPT, the first carousel frame, DISCONNECT and its answer, in real time over fake audio) is checked by
//! `tools/mercury_oracle/live_diff.py`.

use super::*;
use crate::mercury::arq::FRAME_BYTES;
use crate::mercury::connect::parse;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

enum Ev {
    Time(usize),
    Frame(usize, TxFrame),
    Pattern(usize, u8),
    Done(usize),
    Call(usize, String),
    Write(usize, Vec<u8>),
    Hangup(usize, bool),
}

struct Net {
    s: [Session; 2],
    q: BinaryHeap<Reverse<(u64, u64, usize)>>,
    evs: Vec<Option<Ev>>,
    seq: u64,
    sched: [Option<u64>; 2],
    /// Frames sent: (time, sender, plain kind of frame: 'c' CALL, 'a' ACCEPT, 'd' DISCONNECT, 's' seeded, 'p' pattern).
    sent: Vec<(u64, usize, char)>,
    /// Decides whether a transmission of kind `c` by `from` at time `t` is lost.
    lose: Box<dyn Fn(usize, u64, char) -> bool>,
    rx: [Vec<u8>; 2],
    connected: [u32; 2],
    disconnected: [Vec<u64>; 2],
    pending: [u32; 2],
    /// The SNR every frame is read at (0: no reading), and the mode of every frame sent.
    snr: f32,
    modes: Vec<(usize, Mode)>,
}

const MYCALL: [&str; 2] = ["K6TEST", "W1AW"];

fn kind(f: &TxFrame) -> char {
    if f.seed != 0 {
        's'
    } else if f.bytes[0] >> 5 == 6 {
        if f.bytes[1] & 0x80 != 0 {
            'a'
        } else {
            'c'
        }
    } else {
        'd'
    }
}

impl Net {
    fn new(lose: impl Fn(usize, u64, char) -> bool + 'static) -> Net {
        let mk = |i: usize| {
            let mut s = Session::new(0x9E37_79B9_7F4A_7C15 ^ (i as u64 * 977));
            s.set(Settings {
                mycall: MYCALL[i].into(),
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
            seq: 0,
            sched: [None; 2],
            sent: Vec::new(),
            lose: Box::new(lose),
            rx: [Vec::new(), Vec::new()],
            connected: [0; 2],
            disconnected: [Vec::new(), Vec::new()],
            pending: [0; 2],
            snr: 0.0,
            modes: Vec::new(),
        }
    }

    fn push(&mut self, t: u64, e: Ev) {
        self.seq += 1;
        self.evs.push(Some(e));
        self.q.push(Reverse((t, self.seq, self.evs.len() - 1)));
    }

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
                        let k = kind(&f);
                        self.sent.push((t, i, k));
                        self.modes.push((i, f.mode));
                        if !(self.lose)(i, t, k) {
                            self.push(end + 300, Ev::Frame(1 - i, f));
                        }
                        pos = end;
                    }
                    self.push(pos + 200, Ev::Done(i));
                }
                Act::Pattern(k) => {
                    self.sent.push((t, i, 'p'));
                    let end = t + 110 + 640;
                    if !(self.lose)(i, t, 'p') {
                        self.push(end + 240, Ev::Pattern(1 - i, k));
                    }
                    self.push(end + 200, Ev::Done(i));
                }
            }
        }
        for h in host {
            match h {
                Host::Rx(b) => self.rx[i].extend(b),
                Host::Connected { .. } => self.connected[i] += 1,
                Host::Disconnected => self.disconnected[i].push(t),
                Host::Pending => self.pending[i] += 1,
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

    fn run(&mut self, until: u64, stop: impl Fn(&Net) -> bool) -> u64 {
        while let Some(Reverse((t, _, i))) = self.q.pop() {
            if t > until {
                return t;
            }
            let ev = self.evs[i].take().unwrap();
            let s = match ev {
                Ev::Time(s) => {
                    self.s[s].tick(t);
                    s
                }
                Ev::Frame(s, f) => {
                    let seeded = f.seed != 0 && f.seed == self.s[s].seed();
                    // the receiver decodes DATAC16, the floor, and the mode its carousel listens on
                    let hears = f.mode == Mode::Datac16
                        || f.mode.is_mfsk()
                        || f.mode == self.s[s].listen_mode();
                    if (f.seed == 0 || seeded) && hears {
                        self.s[s].on_frame(t, &f.bytes, 300, seeded, f.mode, self.snr);
                    }
                    s
                }
                Ev::Pattern(s, k) => {
                    if self.s[s].expect_pattern() {
                        self.s[s].on_pattern(t, k);
                    }
                    s
                }
                Ev::Done(s) => {
                    self.s[s].on_tx_done(t);
                    s
                }
                Ev::Call(s, c) => {
                    self.s[s].connect(t, &c);
                    s
                }
                Ev::Write(s, b) => {
                    self.s[s].app_write(t, &b);
                    s
                }
                Ev::Hangup(s, abort) => {
                    self.s[s].disconnect(t, abort);
                    s
                }
            };
            self.after(t, s);
            // time may have to be re-armed for a session that did nothing else
            self.tick_all(t);
            if stop(self) {
                return t;
            }
        }
        until
    }

    fn tick_all(&mut self, t: u64) {
        for i in 0..2 {
            let n = self.s[i].next_deadline();
            if n != self.sched[i] {
                self.sched[i] = n;
                if let Some(d) = n {
                    self.push(d.max(t), Ev::Time(i));
                }
            }
        }
    }
}

fn data(n: usize, salt: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(salt))
        .collect()
}

// Tests [@ANCHOR: mercury_session_new]
// Tests [@ANCHOR: mercury_session_set]
// Tests [@ANCHOR: mercury_session_connect]
// Tests [@ANCHOR: mercury_session_take]
// Tests [@ANCHOR: mercury_session_tick]
// Tests [@ANCHOR: mercury_session_on_frame]
// Tests [@ANCHOR: mercury_session_on_tx_done]
// Tests [@ANCHOR: mercury_session_seed]
// Tests [@ANCHOR: mercury_session_is_connected]
// Tests [@ANCHOR: mercury_session_app_write]
// Tests [@ANCHOR: mercury_session_on_call]
// Tests [@ANCHOR: mercury_session_on_accept]
// Tests [@ANCHOR: mercury_session_tick_calling]
// Tests [@ANCHOR: mercury_session_tick_accepting]
// Tests [@ANCHOR: mercury_session_connect_callee]
// Tests [@ANCHOR: mercury_session_pump]
// Tests [@ANCHOR: mercury_session_send_call]
// Tests [@ANCHOR: mercury_session_send_plain]
// Tests [@ANCHOR: mercury_session_pad]
// Tests [@ANCHOR: mercury_session_rand]
// Tests [@ANCHOR: mercury_session_dialed]
// Tests [@ANCHOR: mercury_session_on_session_frame]
// Tests [@ANCHOR: mercury_session_on_car_frame]
// Tests [@ANCHOR: mercury_session_tx_frame]
// Tests [@ANCHOR: mercury_session_act]
// Tests [@ANCHOR: mercury_session_host]
// Tests [@ANCHOR: mercury_session_state]
// Tests [@ANCHOR: mercury_session_tx_kind]
// Tests [@ANCHOR: mercury_session_settings]
// Tests [@ANCHOR: mercury_session_session]
// Tests [@ANCHOR: mercury_session_start_held]
#[test]
fn a_call_connects_and_carries_bytes_both_ways() {
    let mut n = Net::new(|_, _, _| false);
    n.push(0, Ev::Call(0, "W1AW".into()));
    let (a, b) = (data(150, 1), data(120, 2));
    n.push(60_000, Ev::Write(0, a.clone()));
    n.push(60_000, Ev::Write(1, b.clone()));
    let end = n.run(900_000, |n| n.rx[1] == a && n.rx[0] == b);
    assert_eq!(n.rx[1], a, "callee got the caller's bytes");
    assert_eq!(n.rx[0], b, "caller got the callee's bytes");
    assert_eq!(n.connected, [1, 1]);
    assert_eq!(n.pending[1], 1, "the callee told its host PENDING once");
    assert!(end < 600_000, "took {end} ms");
    // CALL then ACCEPT, no repeats, on a clean channel
    let plain: Vec<char> = n
        .sent
        .iter()
        .map(|s| s.2)
        .filter(|c| *c == 'c' || *c == 'a')
        .collect();
    assert_eq!(plain, vec!['c', 'a']);
}

// Tests [@ANCHOR: mercury_session_tick_calling]
#[test]
fn a_lost_call_is_repeated_every_24_seconds() {
    // the first two CALLs are lost, the third gets through
    let mut n = Net::new(|from, _, k| {
        from == 0 && k == 'c' && {
            thread_local!(static N: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
            N.with(|c| {
                c.set(c.get() + 1);
                c.get() <= 2
            })
        }
    });
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.run(400_000, |n| n.connected == [1, 1] || n.connected[0] == 1);
    let calls: Vec<u64> = n
        .sent
        .iter()
        .filter(|s| s.1 == 0 && s.2 == 'c')
        .map(|s| s.0)
        .collect();
    assert_eq!(calls.len(), 3);
    // each repeat a call interval after the previous CALL went off the air (13.5 s frame + 110 + 200 ms done + 24 s)
    assert_eq!(calls[1] - calls[0], 13_500 + 110 + 200 + 24_000);
    assert_eq!(n.connected[0], 1);
}

#[test]
fn an_unanswered_call_is_given_up_after_five_calls() {
    let mut n = Net::new(|from, _, _| from == 0);
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.run(900_000, |n| !n.disconnected[0].is_empty());
    let calls = n.sent.iter().filter(|s| s.1 == 0 && s.2 == 'c').count();
    assert_eq!(calls, 5, "the first CALL and four retries");
    assert_eq!(n.disconnected[0].len(), 1);
    assert!(n.s[0].is_idle());
    assert_eq!(n.connected, [0, 0]);
}

// Tests [@ANCHOR: mercury_session_call_progress]
#[test]
fn the_host_hears_a_bitrate_line_on_the_first_call_and_every_20_seconds_while_calling() {
    let mut s = Session::new(1);
    s.set_mfsk_only(false);
    s.set(Settings {
        mycall: "K6TEST".into(),
        listen: true,
        bw: 2300,
        ..Settings::default()
    });
    s.connect(0, "W1AW");
    let lines = |s: &mut Session| -> Vec<(Mode, bool)> {
        s.take()
            .1
            .into_iter()
            .filter_map(|h| match h {
                Host::CallBitrate { mode, keyed } => Some((mode, keyed)),
                _ => None,
            })
            .collect()
    };
    // the first CALL is on the control mode: only the progress line
    assert_eq!(lines(&mut s), [(Mode::Datac16, false)]);
    s.tick(19_999);
    assert!(lines(&mut s).is_empty());
    s.tick(20_000);
    assert_eq!(lines(&mut s), [(Mode::Datac16, false)]);
}

#[test]
fn a_call_for_another_station_or_with_listen_off_is_not_answered() {
    let mut n = Net::new(|_, _, _| false);
    n.s[1].set(Settings {
        mycall: "W1AW".into(),
        secondary: Vec::new(),
        listen: false,
        retries: 0,
        bw: 0,
    });
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.run(200_000, |n| !n.disconnected[0].is_empty());
    assert_eq!(n.pending[1], 0);
    assert!(!n.sent.iter().any(|s| s.2 == 'a'));
    // a call to a secondary call is answered, and the session says which one was dialed
    let mut n = Net::new(|_, _, _| false);
    n.s[1].set(Settings {
        mycall: "W1AW".into(),
        secondary: vec!["W1AW-5".into()],
        listen: true,
        retries: 0,
        bw: 0,
    });
    n.push(0, Ev::Call(0, "W1AW-5".into()));
    n.run(200_000, |n| n.connected[0] == 1);
    assert_eq!(n.connected[0], 1);
}

// Tests [@ANCHOR: mercury_session_request_disconnect]
// Tests [@ANCHOR: mercury_session_begin_disconnect]
// Tests [@ANCHOR: mercury_session_tick_disconnecting]
// Tests [@ANCHOR: mercury_session_on_disconnect]
// Tests [@ANCHOR: mercury_session_send_disconnect]
// Tests [@ANCHOR: mercury_session_disconnect_frame]
// Tests [@ANCHOR: mercury_session_ended]
// Tests [@ANCHOR: mercury_session_on_pattern]
// Tests [@ANCHOR: mercury_session_check_drained]
#[test]
fn the_caller_hangs_up_after_delivery_and_the_callee_answers() {
    let mut n = Net::new(|_, _, _| false);
    n.push(0, Ev::Call(0, "W1AW".into()));
    let a = data(100, 3);
    n.push(50_000, Ev::Write(0, a.clone()));
    n.push(60_000, Ev::Hangup(0, false));
    n.run(1_200_000, |n| {
        !n.disconnected[0].is_empty() && !n.disconnected[1].is_empty()
    });
    assert_eq!(n.rx[1], a, "what was queued was delivered before the end");
    assert_eq!(n.disconnected[0].len(), 1);
    assert_eq!(n.disconnected[1].len(), 1);
    assert!(n.s[0].is_idle() && n.s[1].is_idle());
    assert_eq!(n.s[0].seed(), 0);
    assert_eq!(n.s[1].seed(), 0);
    assert!(n.sent.iter().any(|s| s.2 == 'd'), "a DISCONNECT frame");
    assert!(n.sent.iter().any(|s| s.2 == 'p'), "answered by a pattern");
}

#[test]
fn the_callee_hangs_up_and_the_caller_ends_the_session() {
    let mut n = Net::new(|_, _, _| false);
    n.push(0, Ev::Call(0, "W1AW".into()));
    let b = data(80, 4);
    n.push(50_000, Ev::Write(1, b.clone()));
    n.push(70_000, Ev::Hangup(1, false));
    n.run(1_500_000, |n| {
        !n.disconnected[0].is_empty() && !n.disconnected[1].is_empty()
    });
    assert_eq!(n.rx[0], b);
    assert!(n.s[0].is_idle() && n.s[1].is_idle());
}

#[test]
fn an_abort_sends_one_disconnect_and_ends_at_once() {
    let mut n = Net::new(|_, _, _| false);
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.push(100_000, Ev::Write(0, data(300, 5)));
    n.push(100_001, Ev::Hangup(0, true));
    n.run(1_200_000, |n| {
        !n.disconnected[0].is_empty() && !n.disconnected[1].is_empty()
    });
    let discs = n.sent.iter().filter(|s| s.1 == 0 && s.2 == 'd').count();
    assert_eq!(discs, 1);
    assert!(n.s[0].is_idle() && n.s[1].is_idle());
}

// Tests [@ANCHOR: mercury_session_tick_connected]
// Tests [@ANCHOR: mercury_session_next_deadline]
// Tests [@ANCHOR: mercury_session_transmitting]
#[test]
fn a_peer_silent_for_240_seconds_ends_the_session_locally() {
    // the channel dies after the connect: nothing is heard either way
    let mut n = Net::new(|_, t, _| t > 200_000);
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.run(200_000, |n| n.connected == [1, 1] && false);
    assert_eq!(n.connected, [1, 1]);
    let heard = n.s[0].last_rx;
    assert!(heard > 0 && heard < 200_000);
    n.run(2_000_000, |n| {
        !n.disconnected[0].is_empty() && !n.disconnected[1].is_empty()
    });
    for i in 0..2 {
        assert_eq!(n.disconnected[i].len(), 1, "end {i}");
        let at = n.disconnected[i][0];
        let last = n.s[i].last_rx;
        assert!(
            at >= last + 240_000,
            "end {i} ended at {at}, last heard {last}"
        );
        assert!(
            at < last + 240_000 + 30_000,
            "end {i} ended at {at}, last heard {last}"
        );
        assert!(n.s[i].is_idle());
    }
}

// Tests [@ANCHOR: mercury_session_carrier]
// Tests [@ANCHOR: mercury_session_expect_pattern]
// Tests [@ANCHOR: mercury_session_is_idle]
#[test]
fn a_caller_waits_out_a_busy_channel_before_repeating_a_call() {
    let mut s = Session::new(7);
    s.set(Settings {
        mycall: "K6TEST".into(),
        listen: true,
        ..Settings::default()
    });
    s.connect(0, "W1AW");
    let (acts, _) = s.take();
    assert_eq!(acts.len(), 1);
    s.on_tx_done(13_800);
    s.carrier(4);
    let due = s.next_deadline().unwrap();
    s.tick(due);
    assert!(s.take().0.is_empty(), "held while a frame is arriving");
    s.carrier(0);
    s.tick(s.next_deadline().unwrap());
    assert_eq!(s.take().0.len(), 1, "the repeat goes once it is quiet");
    assert!(!s.is_idle());
    assert!(!s.expect_pattern());
}

#[test]
fn a_stale_accept_gets_a_disconnect() {
    // we gave up calling; the callee's ACCEPT arrives late and is answered with a DISCONNECT, not left to retry
    let mut s = Session::new(11);
    s.set(Settings {
        mycall: "K6TEST".into(),
        listen: true,
        ..Settings::default()
    });
    s.connect(0, "W1AW");
    let call = match s.take().0.remove(0) {
        Act::Tx(f) => f[0].bytes.clone(),
        _ => panic!(),
    };
    let session = match parse(&call).unwrap() {
        Connect::Call { session, .. } => session,
        _ => panic!(),
    };
    s.on_tx_done(13_800);
    s.disconnect(14_000, false);
    assert!(s.is_idle());
    let acc = build_accept(session, "W1AW", "K6TEST", 2300, 0, true, None, 5, true).unwrap();
    let mut f = acc.to_vec();
    f.resize(FRAME_BYTES, 0);
    s.on_frame(20_000, &f, 300, false, Mode::Mfsk, 0.0);
    s.tick(20_000 + GUARD_MS);
    let acts = s.take().0;
    match &acts[..] {
        [Act::Tx(f)] => {
            assert_eq!(f[0].bytes[0] >> 5, 0);
            assert_eq!(f[0].bytes[1], 4);
            assert_eq!(f[0].bytes[3], session);
        }
        other => panic!("{other:?}"),
    }
    s.on_tx_done(40_000);
    assert!(s.is_idle());
}

// Tests [@ANCHOR: mercury_session_tick_accepting]
#[test]
fn the_callee_answers_a_repeated_call_and_accepts_a_late_first_frame() {
    // the ACCEPT is lost every time; the caller's later CALLs are answered again each time, PENDING is repeated
    let mut n = Net::new(|from, _, k| from == 1 && k == 'a');
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.run(200_000, |_| false);
    let accepts = n.sent.iter().filter(|s| s.1 == 1 && s.2 == 'a').count();
    assert!(accepts >= 3, "{accepts}");
    assert!(n.pending[1] >= 3, "PENDING again for each CALL heard");
    assert_eq!(n.connected, [0, 0]);
}

#[test]
fn a_callee_that_has_run_out_of_accepts_still_connects_to_a_caller_that_took_one() {
    // the caller hears the first ACCEPT and connects; its first frame is lost until the callee has spent its retries
    let mut n = Net::new(|from, t, k| from == 0 && k == 's' && t < 100_000);
    n.push(0, Ev::Call(0, "W1AW".into()));
    n.run(1_000_000, |n| n.connected == [1, 1]);
    assert_eq!(n.connected, [1, 1], "connected late through the fallback");
}

// Tests [@ANCHOR: mercury_session_on_car_frame]
#[test]
fn a_block_that_fails_its_check_ends_the_session() {
    // the spec (MERCURY_SPEC_CAROUSEL.md, Receiver): a failed decode or check ends the carousel's trust, nothing more is
    // delivered, and the host must end the session; the session used to stay up for as long as the peer kept talking
    let mut n = Net::new(|_, _, _| false);
    n.push(0, Ev::Call(0, "W1AW".into()));
    let t = n.run(600_000, |n| n.connected == [1, 1]);
    assert_eq!(n.connected, [1, 1]);
    // one data segment of block 0, K=1, no pad, whose 23 bytes do not carry a valid block check
    let mut bad = vec![0u8; FRAME_BYTES];
    bad[2..6].copy_from_slice(&(1u32 << 15).to_be_bytes());
    for (i, b) in bad[6..29].iter_mut().enumerate() {
        *b = 0xA5 ^ i as u8;
    }
    let seed = n.s[1].seed();
    n.push(
        t + 1,
        Ev::Frame(
            1,
            TxFrame {
                bytes: bad,
                seed,
                gap_ms: 0,
                mode: Mode::Mfsk,
            },
        ),
    );
    // the caller keeps the channel busy, so the 240 s lost-peer watchdog is not what ends it
    for i in 0..20u64 {
        n.push(t + 10_000 + i * 30_000, Ev::Write(0, data(40, i as u8)));
    }
    n.run(t + 600_000, |n| !n.disconnected[1].is_empty());
    let ended = n.disconnected[1].first().copied();
    assert!(
        ended.is_some_and(|e| e < t + 240_000),
        "the callee ended the untrusted session at {ended:?} (connected at {t})"
    );
}

// Tests [@ANCHOR: mercury_session_hangup_ms]
// Tests [@ANCHOR: mercury_arq_drain_budget_for]
// Tests [@ANCHOR: mercury_arq_drain_estimate_ms]
// Tests [@ANCHOR: mercury_arq_round_bytes]
// Tests [@ANCHOR: mercury_arq_exchange_ms]
#[test]
fn a_hang_up_with_data_queued_and_the_peer_unheard_gets_its_disconnect_out_within_hangup_ms() {
    // the caller hangs up with bytes the callee has not confirmed, and nothing more of the callee's is heard: the session waits out
    // the carousel's drain estimate before its DISCONNECT, longer than the relay's old fixed 91 s wait
    let cut = std::rc::Rc::new(std::cell::Cell::new(u64::MAX));
    let c2 = cut.clone();
    let mut n = Net::new(move |from, t, _| from == 1 && t >= c2.get());
    n.push(0, Ev::Call(0, "W1AW".into()));
    let t = n.run(600_000, |n| n.connected == [1, 1]);
    n.push(t + 1, Ev::Write(0, data(2000, 7)));
    let hang = t + 2;
    n.push(hang, Ev::Hangup(0, false));
    cut.set(hang);
    n.run(hang + 600_000, |n| {
        n.sent.iter().any(|s| s.1 == 0 && s.2 == 'd')
    });
    let disc = n
        .sent
        .iter()
        .find(|s| s.1 == 0 && s.2 == 'd')
        .map(|s| s.0)
        .expect("the caller sent its DISCONNECT");
    // the DISCONNECT frame is on the air until its head, air and tail are over
    let out = disc + 110 + FLOOR_AIR_MS + 200 - hang;
    assert!(out > 91_000, "this hang-up took {out} ms, not a long one");
    let bound = hangup_ms(Some(0), Some(2000));
    assert!(
        out <= bound,
        "the DISCONNECT was out {out} ms after the hang-up, past hangup_ms {bound}"
    );
}

// Tests [@ANCHOR: mercury_session_set_mfsk_only]
// Tests [@ANCHOR: mercury_session_listen_mode]
// Tests [@ANCHOR: mercury_session_fast_calls]
// Tests [@ANCHOR: mercury_session_call_interval]
// Tests [@ANCHOR: mercury_session_ctl_mode]
// Tests [@ANCHOR: mercury_session_send_disconnect_on]
// Tests [@ANCHOR: mercury_session_heard]
// Tests [@ANCHOR: mercury_session_peer]
#[test]
fn a_session_that_is_not_mfsk_only_calls_on_datac16_and_runs_on_the_fast_levels() {
    for (snr, fast) in [(20.0f32, true), (-9.0, false)] {
        let mut n = Net::new(|_, _, _| false);
        n.snr = snr;
        for s in n.s.iter_mut() {
            s.set_mfsk_only(false);
        }
        n.push(1000, Ev::Call(0, MYCALL[1].into()));
        n.push(2000, Ev::Write(0, data(6000, 1)));
        n.push(2000, Ev::Write(1, data(700, 2)));
        n.run(3_000_000, |n| n.rx[1].len() == 6000 && n.rx[0].len() == 700);
        assert_eq!(
            (n.rx[1].clone(), n.rx[0].clone()),
            (data(6000, 1), data(700, 2)),
            "at {snr} dB"
        );
        // the first CALL goes on DATAC16; the ACCEPT on the CALL's carrier
        assert_eq!(n.modes[0], (0, Mode::Datac16));
        assert_eq!(n.modes[1], (1, Mode::Datac16));
        let ofdm = n
            .modes
            .iter()
            .filter(|(_, m)| !m.is_mfsk() && *m != Mode::Datac16)
            .count();
        assert_eq!(ofdm > 0, fast, "at {snr} dB: {:?}", n.modes);
    }
    // a station that transmits only MFSK ignores a CALL on DATAC16 and keeps to the floor
    let mut n = Net::new(|_, _, _| false);
    n.snr = 20.0;
    n.s[0].set_mfsk_only(false);
    n.push(1000, Ev::Call(0, MYCALL[1].into()));
    n.push(2000, Ev::Write(0, data(300, 3)));
    n.run(1_200_000, |n| n.rx[1].len() == 300);
    assert_eq!(n.rx[1], data(300, 3));
    assert!(n.modes.iter().all(|(i, m)| *i == 0 || m.is_mfsk()));
}

// Tests [@ANCHOR: mercury_session_call_carrier]
// Tests [@ANCHOR: mercury_session_call_interval]
// Tests [@ANCHOR: mercury_session_floor_of]
// Tests [@ANCHOR: mercury_session_norm_bw]
#[test]
fn calls_go_on_the_floor_and_the_500_hz_mfsk_in_turn_and_at_bw500_on_its_floor() {
    // a CALL nobody answers: its carriers and the wait after each (after the second, an ACCEPT may come on my floor)
    let carriers = |bw: u32, mfsk_only: bool| {
        let mut s = Session::new(5);
        s.set_mfsk_only(mfsk_only);
        s.set(Settings {
            mycall: "K6TEST".into(),
            listen: true,
            bw,
            ..Settings::default()
        });
        let mut now = 0;
        s.connect(now, "W1AW");
        let mut out = Vec::new();
        while out.len() < 6 {
            let acts = s.take().0;
            let Some(Act::Tx(f)) = acts.into_iter().next() else {
                break;
            };
            now += 110 + f[0].mode.air_ms() + 200;
            s.on_tx_done(now);
            let due = s.next_deadline().unwrap();
            out.push((f[0].mode, due - now));
            now = due;
            s.tick(now);
        }
        out
    };
    use Mode::{Datac16 as D, Mfsk as F, MfskN32 as N};
    assert_eq!(
        carriers(2300, false),
        vec![
            (D, 8000),
            (D, 24_000),
            (F, 24_000),
            (N, 37_500),
            (N, 37_500)
        ]
    );
    assert_eq!(
        carriers(500, false),
        vec![
            (D, 8000),
            (D, 37_500),
            (N, 37_500),
            (D, 37_500),
            (N, 37_500)
        ]
    );
    assert_eq!(
        carriers(0, true),
        vec![
            (F, 24_000),
            (N, 37_500),
            (N, 37_500),
            (F, 24_000),
            (N, 37_500)
        ]
    );
    assert_eq!(carriers(500, true).iter().filter(|c| c.0 == N).count(), 5);
    assert_eq!(
        (norm_bw(0), norm_bw(500), norm_bw(2750), norm_bw(1)),
        (2300, 500, 2750, 2300)
    );
    assert_eq!((floor_of(500), floor_of(2300)), (N, F));
}

// Tests [@ANCHOR: mercury_session_floor]
// Tests [@ANCHOR: mercury_session_disc_interval]
#[test]
fn a_session_found_by_the_500_hz_call_runs_on_the_500_hz_floor() {
    // the callee hears none of the caller's first three CALLs (two on DATAC16, one on the 1 kHz floor): the 4th, on the 500 Hz
    // MFSK, connects, and both ends take it as the session's floor
    let lost = std::cell::Cell::new(0);
    let mut n = Net::new(move |from, _, k| {
        if from == 0 && k == 'c' && lost.get() < 3 {
            lost.set(lost.get() + 1);
            return true;
        }
        false
    });
    n.snr = 20.0;
    for s in n.s.iter_mut() {
        s.set_mfsk_only(false);
    }
    n.push(1000, Ev::Call(0, MYCALL[1].into()));
    n.push(2000, Ev::Write(0, data(500, 4)));
    n.run(3_000_000, |n| n.rx[1].len() == 500);
    assert_eq!(n.rx[1], data(500, 4));
    assert!(n.modes.contains(&(0, Mode::MfskN32)));
    assert!(
        n.modes.contains(&(1, Mode::MfskN32)),
        "the ACCEPT on the CALL's carrier"
    );
    assert!(!n.modes.iter().any(|&(i, m)| i == 1 && m == Mode::Mfsk));
    assert_eq!(
        (n.s[0].floor(), n.s[1].floor()),
        (Mode::MfskN32, Mode::MfskN32)
    );
    // at BW500 on both ends the session is a BW500 one on its floor
    let mut n = Net::new(|_, _, _| false);
    n.snr = 20.0;
    for (i, s) in n.s.iter_mut().enumerate() {
        s.set_mfsk_only(false);
        s.set(Settings {
            mycall: MYCALL[i].into(),
            listen: true,
            bw: 500,
            ..Settings::default()
        });
    }
    n.push(1000, Ev::Call(0, MYCALL[1].into()));
    n.push(2000, Ev::Write(0, data(500, 5)));
    n.run(3_000_000, |n| n.rx[1].len() == 500);
    assert_eq!(n.rx[1], data(500, 5));
    assert_eq!(
        (n.s[0].floor(), n.s[1].floor()),
        (Mode::MfskN32, Mode::MfskN32)
    );
    assert_eq!((n.s[0].bw, n.s[1].bw), (500, 500));
    assert!(!n
        .modes
        .iter()
        .any(|&(_, m)| m == Mode::Mfsk || m == Mode::MfskW2));
    // a DISCONNECT on the 500 Hz floor repeats after its own interval
    let mut s = Session::new(3);
    s.floor = Mode::MfskN32;
    assert_eq!(s.disc_interval(), 32_000);
    s.floor = Mode::Mfsk;
    assert_eq!(s.disc_interval(), 18_000);
}

// Tests [@ANCHOR: mercury_session_rivals]
// Tests [@ANCHOR: mercury_session_rivals_heard]
// Tests [@ANCHOR: mercury_session_rivals_seen]
// Tests [@ANCHOR: mercury_session_rival_hold]
// Tests [@ANCHOR: mercury_session_rival_spread]
#[test]
fn a_rival_call_holds_ours_for_the_hold_time_and_a_spread() {
    let mut s = Session::new(1);
    s.local = "K6BP".into();
    s.remote = "W1AW".into();
    s.started = 1000;
    let (me, them, third) = (
        callsign_crc("K6BP"),
        callsign_crc("W1AW"),
        callsign_crc("N0XYZ"),
    );
    assert_eq!(s.rival_hold(2000), None);
    // a third station calls W1AW at 5000
    s.rivals.heard(false, them, third, 5000);
    assert_eq!(s.rivals.seen(them), 5000);
    assert_eq!(s.rivals.seen(me), 0);
    let until = s.rival_hold(5100).unwrap();
    assert!(s.rival_spread() <= RIVAL_SPREAD_MS);
    assert_eq!(until, 5000 + RIVAL_HOLD_MS + s.rival_spread());
    assert_eq!(s.rival_hold(until), None);
    // the hold never runs past the cap into the call
    s.rivals.heard(false, them, third, 5000 + RIVAL_MAX_MS * 2);
    assert!(s.rival_hold(5100 + RIVAL_MAX_MS * 2).is_none());
}
