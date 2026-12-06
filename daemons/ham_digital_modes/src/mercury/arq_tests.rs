// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the carousel ARQ. Agreement with Mercury's own carousel (frames, patterns, deadlines and state at every step of scripted
//! sessions) is checked by `tools/mercury_oracle/arq_diff.py`; these tests check the codes, the wire layouts and whole sessions in process.

use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn bytes(seed: &mut u64, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng(seed) as u8).collect()
}

// Tests [@ANCHOR: mercury_arq_gf]
// Tests [@ANCHOR: mercury_arq_gf_mul]
// Tests [@ANCHOR: mercury_arq_gf_inv]
// Tests [@ANCHOR: mercury_arq_gen_coef]
// Tests [@ANCHOR: mercury_arq_rs_piece]
// Tests [@ANCHOR: mercury_arq_rs_decode]
#[test]
fn erasure_code_rebuilds_a_block_from_any_k_pieces() {
    let mut s = 0x1234_5678_9abc_def1u64;
    for k in [1usize, 2, 7, 20, 96] {
        let data: Vec<Vec<u8>> = (0..k).map(|_| bytes(&mut s, PIECE)).collect();
        // a systematic code: the first k pieces are the data
        assert_eq!(rs_piece(&data, 0), data[0]);
        let mut idx: Vec<usize> = (0..256 - k + k).collect();
        idx.retain(|&i| i < k + 40);
        for _ in 0..5 {
            for i in (1..idx.len()).rev() {
                idx.swap(i, (rng(&mut s) as usize) % (i + 1));
            }
            let pcs: Vec<(usize, Vec<u8>)> =
                idx[..k].iter().map(|&i| (i, rs_piece(&data, i))).collect();
            let back = rs_decode(k, &pcs).expect("decodes");
            assert_eq!(back, data, "k={k}");
        }
    }
    // duplicate or out of range indices are refused
    let data = vec![vec![1u8; PIECE]; 2];
    assert!(rs_decode(2, &[(0, data[0].clone()), (0, data[0].clone())]).is_none());
    assert!(rs_decode(2, &[(0, data[0].clone())]).is_none());
    assert_eq!(gf_mul(gf_inv(7), 7), 1);
    assert_eq!(gen_coef(3, 1, 1), 1);
    assert_eq!(gen_coef(3, 1, 0), 0);
}

// Tests [@ANCHOR: mercury_arq_crc32_step]
// Tests [@ANCHOR: mercury_arq_block_check]
#[test]
fn block_check_is_keyed_and_covers_the_bytes() {
    // CRC-32 (IEEE) of "123456789" is 0xCBF43926.
    assert_eq!(!crc32_step(0xFFFF_FFFF, b"123456789"), 0xCBF4_3926);
    let a = block_check(1, 0, 3, b"hello");
    assert_ne!(a, block_check(2, 0, 3, b"hello"));
    assert_ne!(a, block_check(1, 1, 3, b"hello"));
    assert_ne!(a, block_check(1, 0, 4, b"hello"));
    assert_ne!(a, block_check(1, 0, 3, b"hellp"));
}

// Tests [@ANCHOR: mercury_arq_mode_keydown_cap]
// Tests [@ANCHOR: mercury_arq_round_air]
// Tests [@ANCHOR: mercury_arq_keydown_cap]
// Tests [@ANCHOR: mercury_arq_peer_keydown_cap]
// Tests [@ANCHOR: mercury_arq_mode_round_air]
// Tests [@ANCHOR: mercury_arq_pieces_per_frame]
// Tests [@ANCHOR: mercury_arq_s_ctl_ms]
// Tests [@ANCHOR: mercury_arq_s_ctl_for]
// Tests [@ANCHOR: mercury_arq_s_round_ms]
// Tests [@ANCHOR: mercury_arq_r_cap_ms]
// Tests [@ANCHOR: mercury_arq_r_floor_ms]
// Tests [@ANCHOR: mercury_arq_slot_period]
// Tests [@ANCHOR: mercury_arq_turn_quantum]
// Tests [@ANCHOR: mercury_arq_turn_cap]
#[test]
fn floor_timing_constants() {
    let mut c = Carousel::new(&Config::floor_only(true, 13_500, 1, 0));
    c.start(0);
    assert_eq!(c.keydown_cap(0), 2);
    assert_eq!(c.peer_keydown_cap(0), 2);
    assert_eq!(c.pieces_per_frame(0), 4);
    assert_eq!(mode_round_air(Mode::Mfsk, 2), 27_200);
    assert_eq!(c.round_air(0, 2), 27_200);
    assert_eq!(mode_keydown_cap(Mode::Datac4, 30_000), 3);
    assert_eq!(mode_keydown_cap(Mode::MfskN32, 30_000), 1);
    assert_eq!(
        (
            Mode::Datac1.air_ms(),
            Mode::Datac1.payload(),
            mode_gap(Mode::Datac1)
        ),
        (4810, 510, 100)
    );
    assert_eq!(c.s_ctl_ms(), 410 + 13_500 + 200);
    assert_eq!(c.s_ctl_for(true), c.s_ctl_ms());
    assert_eq!(c.s_round_ms(0, 2), 410 + 27_200 + 200);
    assert_eq!(c.r_floor_ms(), c.s_round_ms(0, 2));
    assert_eq!(c.r_cap_ms(), 410 + mode_round_air(Mode::Qam16c2, 9) + 200);
    assert_eq!(
        c.slot_period(4500, 27_810),
        27_810 + 4500 + 4500 + 1400 + c.s_ctl_ms()
    );
    assert_eq!(c.turn_quantum(0), 54_400);
    assert_eq!(c.turn_cap(0), 69_400);
}

// Tests [@ANCHOR: mercury_arq_encode_ctl]
// Tests [@ANCHOR: mercury_arq_decode_ctl]
#[test]
fn control_message_round_trips_and_bad_fields_are_refused() {
    let mut m = Msg::new(Typ::Poll);
    m.has_data = true;
    m.poll_id = 9;
    m.ctl_deaf = true;
    m.n = 2;
    m.loss16 = 3;
    m.base = 5;
    m.need = [0, 4, UNSEEN, 96, 1, 2, 3, UNSEEN];
    m.gap = 7;
    m.hi = 6;
    m.unopened = true;
    m.short_rung = true;
    m.backlog = 2;
    let b = encode_ctl(&m);
    let d = decode_ctl(&LADDER, &b).unwrap();
    assert_eq!(
        (d.typ, d.has_data, d.poll_id, d.ctl_deaf, d.n, d.loss16, d.base),
        (Typ::Poll, true, 9, true, 2, 3, 5)
    );
    assert_eq!(d.need, m.need);
    assert_eq!(
        (d.gap, d.hi, d.unopened, d.short_rung, d.backlog),
        (7, 6, true, true, 2)
    );
    m.ending = true;
    assert_eq!(decode_ctl(&LADDER, &encode_ctl(&m)).unwrap().typ, Typ::Poll);
    assert!(decode_ctl(&LADDER, &encode_ctl(&m)).unwrap().ending);
    for t in [Typ::Req, Typ::Status] {
        assert_eq!(
            decode_ctl(&LADDER, &encode_ctl(&Msg::new(t))).unwrap().typ,
            t
        );
    }
    // level 7, a poll larger than a keydown holds, a need above 96
    let mut bad = b;
    bad[1] = 7 << 5;
    assert!(decode_ctl(&LADDER, &bad).is_none());
    let mut bad = b;
    bad[1] = 5 << 1;
    assert!(
        decode_ctl(&LADDER, &bad).is_none(),
        "five floor frames do not fit a keydown"
    );
    let mut m2 = Msg::new(Typ::Poll);
    m2.need[0] = 97;
    assert!(decode_ctl(&LADDER, &encode_ctl(&m2)).is_none());
    assert!(decode_ctl(&LADDER, &b[..13]).is_none());
}

// Tests [@ANCHOR: mercury_arq_decode_data]
// Tests [@ANCHOR: mercury_arq_put_seg_hdr]
// Tests [@ANCHOR: mercury_arq_resolve16]
#[test]
fn data_frame_layout() {
    let mut c = Carousel::new(&Config::floor_only(true, 13_500, 7, 0));
    c.start(0);
    c.app_write(&[0xAB; 100]);
    c.tx_n = 2;
    let fr = c.build_round(0, 2, 9, 0);
    assert_eq!(fr.len(), 2);
    let m = decode_data(&fr[0].bytes, PIECE).unwrap();
    assert_eq!((m.left, m.poll_id, m.hi, m.slot), (1, 9, 0, 0));
    assert!(m.ctl_deaf && !m.pat_anchor && !m.unopened);
    assert_eq!(m.segs.len(), 1);
    let s = &m.segs[0];
    assert_eq!((s.block, s.k, s.first), (0, 5, 0));
    assert_eq!(s.count, 4);
    assert_eq!(s.pad, 5 * PIECE - 104);
    assert_eq!(&s.pieces[..23], &[0xAB; 23]);
    // the second frame continues with the fifth piece (the one holding the end of the data and the check), then repair
    let m2 = decode_data(&fr[1].bytes, PIECE).unwrap();
    assert_eq!(m2.left, 0);
    assert_eq!(m2.segs[0].first, 4);
    assert_eq!(fr[1].gap_ms, 200);
    // a segment that overruns the frame is refused
    let mut bad = fr[0].bytes.clone();
    bad[FRAME_HDR + 1] |= 0x80;
    assert!(decode_data(&bad[..40], PIECE).is_none());
    assert_eq!(resolve16(250, 1), 1);
    assert_eq!(resolve16(250, 14), 254);
    assert_eq!(resolve16(2, 15), 255);
    assert_eq!(resolve16(10, 2), 2);
}

#[derive(Debug)]
enum Ev {
    Time(usize, u64),
    Frame(usize, Vec<u8>, u64, Mode),
    Pattern(usize, u8),
    Done(usize),
    App(usize, Vec<u8>),
}

struct Net {
    c: [Carousel; 2],
    q: BinaryHeap<Reverse<(u64, u64, usize)>>,
    evs: Vec<Option<Ev>>,
    seq: u64,
    sched: [Option<u64>; 2],
    tx: [(u64, u64); 2],
    got: [Vec<u8>; 2],
    confirmed: [usize; 2],
    collisions: u32,
    loss: f64,
    seed: u64,
    log: Vec<String>,
    /// A ladder session over a channel of this SNR (dB); None: both ends transmit only MFSK.
    snr: Option<f32>,
    bound: [Mode; 2],
    sent_modes: Vec<Mode>,
}

impl Net {
    fn new(loss: f64, seed: u64) -> Net {
        let mk = |master| Carousel::new(&Config::floor_only(master, 13_500, 0x1234, 0));
        Net::with([mk(true), mk(false)], loss, seed, None)
    }

    /// Both ends of a session that is not MFSK-only, connected as the connect would leave them at `snr` dB both ways.
    fn ladder(snr: f32, loss: f64, seed: u64) -> Net {
        let deaf = if snr < -7.0 { DEAF_SNR } else { 0 };
        let lv = if deaf != 0 { 0 } else { start_level(snr) };
        let cfg = |master: bool| Config {
            master,
            bw_hz: 2300,
            floor_n32: false,
            block_key: 0x1234,
            max_keydown_ms: 0,
            rx_level: lv,
            tx_level: if master { lv as i32 } else { -1 },
            max_level: 6,
            deaf,
            peer_deaf: if master { deaf } else { 0 },
            my_snr: snr,
            peer_snr: if master { snr } else { 0.0 },
        };
        Net::with(
            [Carousel::new(&cfg(true)), Carousel::new(&cfg(false))],
            loss,
            seed,
            Some(snr),
        )
    }

    fn with(c: [Carousel; 2], loss: f64, seed: u64, snr: Option<f32>) -> Net {
        Net {
            c,
            q: BinaryHeap::new(),
            evs: Vec::new(),
            seq: 0,
            sched: [None; 2],
            tx: [(0, 0); 2],
            got: [Vec::new(), Vec::new()],
            confirmed: [0; 2],
            collisions: 0,
            loss,
            seed,
            log: Vec::new(),
            snr,
            bound: [Mode::Mfsk; 2],
            sent_modes: Vec::new(),
        }
    }

    fn push(&mut self, t: u64, e: Ev) {
        self.seq += 1;
        self.evs.push(Some(e));
        self.q.push(Reverse((t, self.seq, self.evs.len() - 1)));
    }

    fn lost(&mut self) -> bool {
        self.loss > 0.0 && (rng(&mut self.seed) % 10_000) as f64 / 10_000.0 < self.loss
    }

    fn after(&mut self, t: u64, s: usize) {
        for o in self.c[s].take_out() {
            match o {
                Out::Keydown(fr) => {
                    let mut pos = t + 110;
                    for (j, f) in fr.iter().enumerate() {
                        if j > 0 {
                            pos += f.gap_ms as u64;
                        }
                        let (start, end) = (pos, pos + f.mode.air_ms());
                        pos = end;
                        self.sent_modes.push(f.mode);
                        let (ts, te) = self.tx[1 - s];
                        let heard = match self.snr {
                            None => true,
                            Some(db) => {
                                db >= f.mode.min_db() + 1.0
                                    && (f.mode.is_control() || f.mode == self.bound[1 - s])
                            }
                        };
                        if start < te && end > ts {
                            self.collisions += 1;
                        } else if heard && !self.lost() {
                            self.push(end + 300, Ev::Frame(1 - s, f.bytes.clone(), 300, f.mode));
                        }
                    }
                    self.tx[s] = (t, pos + 200);
                    self.push(pos + 200, Ev::Done(s));
                }
                Out::Pattern(k) => {
                    let (start, end) = (t + 110, t + 110 + 640);
                    self.tx[s] = (t, end + 200);
                    self.push(end + 200, Ev::Done(s));
                    let (ts, te) = self.tx[1 - s];
                    if start < te && end > ts {
                        self.collisions += 1;
                    } else if !self.lost() {
                        self.push(end + 240, Ev::Pattern(1 - s, k));
                    }
                }
                Out::Bind(m) => self.bound[s] = m,
                Out::Deliver(b) => self.got[s].extend(b),
                Out::Confirmed(n) => self.confirmed[s] += n,
                Out::End => self.log.push(format!("{t} {s} end")),
            }
        }
        let n = self.c[s].next_deadline();
        if n != self.sched[s] {
            self.sched[s] = n;
            if let Some(d) = n {
                self.push(d.max(t), Ev::Time(s, d));
            }
        }
    }

    fn run(&mut self, until: u64, stop: impl Fn(&Net) -> bool) -> u64 {
        for s in 0..2 {
            self.c[s].start(0);
            self.after(0, s);
        }
        while let Some(Reverse((t, _, i))) = self.q.pop() {
            if t > until {
                return t;
            }
            let ev = self.evs[i].take().unwrap();
            let s = match ev {
                Ev::Time(s, d) => {
                    if self.sched[s] != Some(d) {
                        continue;
                    }
                    self.c[s].on_time(t);
                    s
                }
                Ev::Frame(s, b, age, mode) => {
                    let snr = self.snr.unwrap_or(0.0);
                    self.c[s].on_frame(t, &b, age, mode, mode.is_control(), snr);
                    s
                }
                Ev::Pattern(s, k) => {
                    self.c[s].on_pattern(t, k);
                    s
                }
                Ev::Done(s) => {
                    self.c[s].on_tx_done(t);
                    s
                }
                Ev::App(s, b) => {
                    self.c[s].app_write(&b);
                    self.c[s].on_app_data(t);
                    s
                }
            };
            self.after(t, s);
            if stop(self) {
                return t;
            }
        }
        until
    }
}

// Tests [@ANCHOR: mercury_arq_new]
// Tests [@ANCHOR: mercury_arq_start]
// Tests [@ANCHOR: mercury_arq_app_write]
// Tests [@ANCHOR: mercury_arq_take_out]
// Tests [@ANCHOR: mercury_arq_on_frame]
// Tests [@ANCHOR: mercury_arq_on_tx_done]
// Tests [@ANCHOR: mercury_arq_on_pattern]
// Tests [@ANCHOR: mercury_arq_on_app_data]
// Tests [@ANCHOR: mercury_arq_on_time]
// Tests [@ANCHOR: mercury_arq_next_deadline]
// Tests [@ANCHOR: mercury_arq_keydown]
// Tests [@ANCHOR: mercury_arq_block_k_for]
// Tests [@ANCHOR: mercury_arq_open_block]
// Tests [@ANCHOR: mercury_arq_apply_need]
// Tests [@ANCHOR: mercury_arq_build_round]
// Tests [@ANCHOR: mercury_arq_round_n]
// Tests [@ANCHOR: mercury_arq_send_round]
// Tests [@ANCHOR: mercury_arq_put_ctl]
// Tests [@ANCHOR: mercury_arq_my_backlog]
// Tests [@ANCHOR: mercury_arq_send_status]
// Tests [@ANCHOR: mercury_arq_send_req]
// Tests [@ANCHOR: mercury_arq_s_round_fit]
// Tests [@ANCHOR: mercury_arq_m_round_fit]
// Tests [@ANCHOR: mercury_arq_tx_on_pattern]
// Tests [@ANCHOR: mercury_arq_level_earned]
// Tests [@ANCHOR: mercury_arq_peer_outstanding]
// Tests [@ANCHOR: mercury_arq_poll_size]
// Tests [@ANCHOR: mercury_arq_decode_block]
// Tests [@ANCHOR: mercury_arq_deliver_in_order]
// Tests [@ANCHOR: mercury_arq_peer_direction_done]
// Tests [@ANCHOR: mercury_arq_take_pieces]
// Tests [@ANCHOR: mercury_arq_fill_poll]
// Tests [@ANCHOR: mercury_arq_rx_score]
// Tests [@ANCHOR: mercury_arq_rx_round_size]
// Tests [@ANCHOR: mercury_arq_rx_measure]
// Tests [@ANCHOR: mercury_arq_rx_next]
// Tests [@ANCHOR: mercury_arq_rx_frame]
// Tests [@ANCHOR: mercury_arq_arm]
// Tests [@ANCHOR: mercury_arq_peer_keyed]
// Tests [@ANCHOR: mercury_arq_has_data]
// Tests [@ANCHOR: mercury_arq_unopened]
// Tests [@ANCHOR: mercury_arq_kd]
// Tests [@ANCHOR: mercury_arq_phase]
// Tests [@ANCHOR: mercury_arq_mstate]
// Tests [@ANCHOR: mercury_arq_anc]
// Tests [@ANCHOR: mercury_arq_held]
// Tests [@ANCHOR: mercury_arq_typ]
// Tests [@ANCHOR: mercury_arq_endreq]
// Tests [@ANCHOR: mercury_arq_frame]
// Tests [@ANCHOR: mercury_arq_out]
// Tests [@ANCHOR: mercury_arq_seg]
// Tests [@ANCHOR: mercury_arq_msg]
// Tests [@ANCHOR: mercury_arq_sblock]
// Tests [@ANCHOR: mercury_arq_rblock]
// Tests [@ANCHOR: mercury_arq_mlog]
// Tests [@ANCHOR: mercury_arq_anchor]
// Tests [@ANCHOR: mercury_arq_gf_tables]
// Tests [@ANCHOR: mercury_arq_config]
// Tests [@ANCHOR: mercury_arq_carousel]
#[test]
fn both_ways_over_a_clean_channel() {
    let mut s = 99u64;
    let (a, b) = (bytes(&mut s, 1500), bytes(&mut s, 700));
    let mut n = Net::new(0.0, 1);
    n.push(1000, Ev::App(0, a.clone()));
    n.push(1000, Ev::App(1, b.clone()));
    let t = n.run(2_000_000, |n| {
        n.got[1].len() >= 1500 && n.got[0].len() >= 700
    });
    assert_eq!(n.got[1], a);
    assert_eq!(n.got[0], b);
    assert_eq!(n.collisions, 0);
    assert!(t < 1_200_000, "took {t} ms");
    assert!(n.c[0].failed().is_none() && n.c[1].failed().is_none());
    // everything the caller sent is confirmed once its blocks are retired, and the keydowns never overran their slots
    let t2 = n.run(t + 600_000, |_| false);
    assert!(t2 > 0);
    assert_eq!(n.confirmed[0], 1500);
    assert_eq!(n.c[0].overruns(), 0);
    assert!(n.c[0].is_drained() && n.c[1].is_drained());
}

// Tests [@ANCHOR: mercury_arq_m_log_add]
// Tests [@ANCHOR: mercury_arq_m_free_from]
// Tests [@ANCHOR: mercury_arq_m_close_from]
// Tests [@ANCHOR: mercury_arq_m_close_slot]
// Tests [@ANCHOR: mercury_arq_m_close_spent]
// Tests [@ANCHOR: mercury_arq_m_watch]
// Tests [@ANCHOR: mercury_arq_mslot_lo]
// Tests [@ANCHOR: mercury_arq_mslot_hi]
// Tests [@ANCHOR: mercury_arq_defer_if_busy]
// Tests [@ANCHOR: mercury_arq_send_poll]
// Tests [@ANCHOR: mercury_arq_send_pattern]
// Tests [@ANCHOR: mercury_arq_asked_n]
// Tests [@ANCHOR: mercury_arq_m_enter]
// Tests [@ANCHOR: mercury_arq_m_plan]
// Tests [@ANCHOR: mercury_arq_kind_len]
// Tests [@ANCHOR: mercury_arq_m_note]
// Tests [@ANCHOR: mercury_arq_m_key_plan]
// Tests [@ANCHOR: mercury_arq_m_try]
// Tests [@ANCHOR: mercury_arq_m_start_recv]
// Tests [@ANCHOR: mercury_arq_m_decide_idle]
// Tests [@ANCHOR: mercury_arq_m_decide_send]
// Tests [@ANCHOR: mercury_arq_m_decide_recv]
// Tests [@ANCHOR: mercury_arq_m_decide]
// Tests [@ANCHOR: mercury_arq_m_timer]
// Tests [@ANCHOR: mercury_arq_m_heard_end]
// Tests [@ANCHOR: mercury_arq_m_on_data]
// Tests [@ANCHOR: mercury_arq_m_on_ctl]
// Tests [@ANCHOR: mercury_arq_s_anchor]
// Tests [@ANCHOR: mercury_arq_s_heard_m]
// Tests [@ANCHOR: mercury_arq_s_answer]
// Tests [@ANCHOR: mercury_arq_s_slot]
// Tests [@ANCHOR: mercury_arq_s_on_data]
// Tests [@ANCHOR: mercury_arq_s_on_ctl]
// Tests [@ANCHOR: mercury_arq_peer_ended]
// Tests [@ANCHOR: mercury_arq_pattern_in_time]
#[test]
fn lossy_channel_still_delivers_in_order_without_collisions() {
    for (loss, seed) in [(0.2, 5u64), (0.4, 9)] {
        let mut s = seed;
        let (a, b) = (bytes(&mut s, 900), bytes(&mut s, 400));
        let mut n = Net::new(loss, seed);
        n.push(500, Ev::App(0, a.clone()));
        n.push(500, Ev::App(1, b.clone()));
        n.run(4_000_000, |n| {
            n.got[1].len() >= 900 && n.got[0].len() >= 400
        });
        assert_eq!(n.got[1], a, "loss {loss}");
        assert_eq!(n.got[0], b, "loss {loss}");
        assert_eq!(n.collisions, 0);
        assert!(n.c[0].failed().is_none() && n.c[1].failed().is_none());
    }
}

// Tests [@ANCHOR: mercury_arq_wish_end]
// Tests [@ANCHOR: mercury_arq_request_end]
// Tests [@ANCHOR: mercury_arq_peer_ending]
// Tests [@ANCHOR: mercury_arq_is_idle]
// Tests [@ANCHOR: mercury_arq_drain_budget_ms]
// Tests [@ANCHOR: mercury_arq_free_at]
// Tests [@ANCHOR: mercury_arq_log_disconnect]
#[test]
fn ending_the_session() {
    // The callee's application hangs up while the caller sends: its polls say so and the caller reports it.
    let mut s = 3u64;
    let mut n = Net::new(0.0, 1);
    n.push(500, Ev::App(0, bytes(&mut s, 1200)));
    n.run(130_000, |_| false);
    n.c[1].wish_end();
    n.run(900_000, |n| n.c[0].peer_ending());
    assert!(n.c[0].peer_ending());
    // the callee's next slot carries the DISCONNECT once asked
    let mut n = Net::new(0.0, 1);
    n.run(100_000, |_| false);
    n.c[1].request_end();
    n.run(400_000, |n| n.log.iter().any(|l| l.ends_with("end")));
    assert!(n.log.iter().any(|l| l.ends_with("end")), "no END");
    // the caller keeps clear of the callee's slots after a DISCONNECT of its own
    let mut m = Carousel::new(&Config::floor_only(true, 13_500, 1, 0));
    m.log_disconnect(1000, 900);
    let at = m.free_at(1000, 14_000);
    assert!(at > 1000 + 900, "free at {at}");
    assert_eq!(m.free_at(1000, 1), at.min(m.free_at(1000, 1)));
    assert!(m.drain_budget_ms() > 3 * 27_000);
    assert_eq!(
        Carousel::new(&Config::floor_only(false, 13_500, 1, 0)).free_at(5, 9),
        5
    );
}

// Tests [@ANCHOR: mercury_arq_state_line]
// Tests [@ANCHOR: mercury_arq_failed]
// Tests [@ANCHOR: mercury_arq_is_drained]
// Tests [@ANCHOR: mercury_arq_tx_inflight]
// Tests [@ANCHOR: mercury_arq_expect_pattern]
// Tests [@ANCHOR: mercury_arq_overruns]
#[test]
fn state_and_flags_of_a_fresh_session() {
    let mut c = Carousel::new(&Config::floor_only(true, 13_500, 1, 0));
    c.start(0);
    assert_eq!(c.next_deadline(), Some(1));
    assert!(
        c.failed().is_none() && !c.expect_pattern() && c.overruns() == 0 && c.tx_inflight() == 0
    );
    assert!(!c.is_idle());
    assert!(c.state_line().starts_with("idle=0 busy=0 ph=0"));
    // a block that fails its check or two frames that disagree end the session's trust
    let mut s = Carousel::new(&Config::floor_only(false, 13_500, 1, 0));
    let mut x = Carousel::new(&Config::floor_only(true, 13_500, 2, 0));
    x.start(0);
    x.app_write(b"hello");
    let fr = x.build_round(0, 1, 0, 0);
    s.start(0);
    s.on_frame(100, &fr[0].bytes, 0, Mode::Mfsk, false, 0.0);
    assert_eq!(s.failed(), Some("a block failed its check"));
}

// Tests [@ANCHOR: mercury_arq_tool_main]
#[test]
fn tool_protocol_is_covered_by_the_harness() {
    // `mercury-arq-tool` is a thin line protocol over `Carousel`; arq_diff.py drives it against Mercury's own carousel. Here: the
    // state line it prints starts with the fields the oracle driver prints, in the same order.
    let c = Carousel::new(&Config::floor_only(false, 13_500, 1, 0));
    let fields: Vec<String> = c
        .state_line()
        .split(' ')
        .map(|f| f.split('=').next().unwrap().to_string())
        .collect();
    assert_eq!(
        fields.join(" "),
        "idle busy ph ms plan mk pid txpid txn pn rs fw fs reqs nsb rbase nid pdata fpat fstr brk hi nm dl le anc tl pl rl ok deaf snr pw r"
    );
}

// Tests [@ANCHOR: mercury_arq_mode]
// Tests [@ANCHOR: mercury_arq_mode_name]
// Tests [@ANCHOR: mercury_arq_mode_from_name]
// Tests [@ANCHOR: mercury_arq_mode_air_ms]
// Tests [@ANCHOR: mercury_arq_mode_payload]
// Tests [@ANCHOR: mercury_arq_mode_is_mfsk]
// Tests [@ANCHOR: mercury_arq_mode_min_db]
// Tests [@ANCHOR: mercury_arq_mode_bitrate_code]
// Tests [@ANCHOR: mercury_arq_ladder_for]
// Tests [@ANCHOR: mercury_arq_level_of_mode]
// Tests [@ANCHOR: mercury_arq_start_level]
// Tests [@ANCHOR: mercury_arq_piece_for_start]
// Tests [@ANCHOR: mercury_arq_snr_of_code]
// Tests [@ANCHOR: mercury_arq_mode_gap]
// Tests [@ANCHOR: mercury_arq_config_floor_only]
// Tests [@ANCHOR: mercury_arq_snr_code]
#[test]
fn snr_code_saturates_on_infinite_readings() {
    // `as i64` saturates for +inf and 1e30; adding the 24 dB offset used to overflow (panic with overflow checks on).
    assert_eq!(snr_code(f32::INFINITY), 62);
    assert_eq!(snr_code(1e30), 62);
    assert_eq!(snr_code(f32::NEG_INFINITY), 0);
    assert_eq!(snr_code(f32::MAX), 62);
    assert_eq!(snr_code(f32::MIN), 0);
}

#[test]
fn ladder_tables() {
    for m in ALL_MODES {
        assert_eq!(Mode::from_name(m.name()), Some(m));
    }
    assert_eq!(ladder_for(2300, false), LADDER);
    assert_eq!(ladder_for(500, false)[4], Mode::Datan1);
    assert_eq!(ladder_for(2750, false)[6], Mode::Qam16c2w);
    assert_eq!(ladder_for(2300, true)[0], Mode::MfskN32);
    assert_eq!(level_of_mode(Mode::MfskN32), Some(0));
    assert_eq!(level_of_mode(Mode::Datac15), Some(1));
    assert_eq!(level_of_mode(Mode::Qam16n2), Some(6));
    assert_eq!(level_of_mode(Mode::Datac16), None);
    assert_eq!(
        [-9.0, -3.0, 1.0, 7.9, 8.0, 10.5, 16.5].map(start_level),
        [0, 1, 3, 3, 4, 5, 6]
    );
    assert_eq!((piece_for_start(0), piece_for_start(3)), (23, 24));
    assert_eq!(snr_code(f32::NAN), 63);
    assert_eq!(
        (snr_code(-30.0), snr_code(2.5), snr_code(50.0)),
        (0, 26, 62)
    );
    assert_eq!(snr_of_code(26), 2.0);
    assert!(snr_of_code(63).is_nan());
    assert_eq!(
        (
            mode_gap(Mode::Qam16c2),
            mode_gap(Mode::Qam16c2w),
            mode_gap(Mode::MfskW2)
        ),
        (200, 100, 200)
    );
    assert!(Mode::MfskW2.is_mfsk() && !Mode::Datac16.is_mfsk());
    assert_eq!(
        (Mode::Mfsk.bitrate_code(), Mode::Qam16c2.bitrate_code()),
        (100, 25)
    );
    assert_eq!(Mode::Datac3.min_db(), -1.0);
    let c = Carousel::new(&Config::floor_only(true, 13_500, 1, 0));
    assert_eq!(
        (c.max_level, c.deaf, c.peer_deaf),
        (0, DEAF_MFSK_TX, DEAF_MFSK_TX)
    );
}

// Tests [@ANCHOR: mercury_arq_rung_stats]
// Tests [@ANCHOR: mercury_arq_floor_ladder_mode]
// Tests [@ANCHOR: mercury_arq_peer_ctl_deaf]
// Tests [@ANCHOR: mercury_arq_lmode]
// Tests [@ANCHOR: mercury_arq_level_air]
// Tests [@ANCHOR: mercury_arq_burst_gap]
// Tests [@ANCHOR: mercury_arq_capped]
// Tests [@ANCHOR: mercury_arq_behind_ctl_n]
// Tests [@ANCHOR: mercury_arq_ctl_air_max]
// Tests [@ANCHOR: mercury_arq_d_of_mode]
// Tests [@ANCHOR: mercury_arq_cap_level]
// Tests [@ANCHOR: mercury_arq_cap_tx]
// Tests [@ANCHOR: mercury_arq_my_snr]
// Tests [@ANCHOR: mercury_arq_peer_hears_me_db]
// Tests [@ANCHOR: mercury_arq_ctl_on_floor]
// Tests [@ANCHOR: mercury_arq_peer_ctl_on_floor]
// Tests [@ANCHOR: mercury_arq_take_peer_snr]
// Tests [@ANCHOR: mercury_arq_note_peer_ctl_deaf]
// Tests [@ANCHOR: mercury_arq_peer_data_heard]
// Tests [@ANCHOR: mercury_arq_peer_heard]
// Tests [@ANCHOR: mercury_arq_ctl_deaf_on_asks]
// Tests [@ANCHOR: mercury_arq_ctl_deaf_on_floor_silence]
// Tests [@ANCHOR: mercury_arq_ctl_loss_expired]
// Tests [@ANCHOR: mercury_arq_level_rate]
// Tests [@ANCHOR: mercury_arq_level_marginal]
// Tests [@ANCHOR: mercury_arq_level_delivery]
// Tests [@ANCHOR: mercury_arq_level_dark]
// Tests [@ANCHOR: mercury_arq_level_dead]
// Tests [@ANCHOR: mercury_arq_level_gated]
// Tests [@ANCHOR: mercury_arq_level_allowed]
// Tests [@ANCHOR: mercury_arq_reprobe_due]
// Tests [@ANCHOR: mercury_arq_round_overhead]
// Tests [@ANCHOR: mercury_arq_air_fraction]
// Tests [@ANCHOR: mercury_arq_level_potential]
// Tests [@ANCHOR: mercury_arq_probe_every]
// Tests [@ANCHOR: mercury_arq_low_reading]
// Tests [@ANCHOR: mercury_arq_fall_level]
// Tests [@ANCHOR: mercury_arq_deaf_rung]
// Tests [@ANCHOR: mercury_arq_short_rung]
// Tests [@ANCHOR: mercury_arq_peer_next_guess]
// Tests [@ANCHOR: mercury_arq_peer_backlog_bytes]
// Tests [@ANCHOR: mercury_arq_m_peer_expect]
// Tests [@ANCHOR: mercury_arq_s_peer_expect]
// Tests [@ANCHOR: mercury_arq_s_idle_rung]
// Tests [@ANCHOR: mercury_arq_both_ok]
// Tests [@ANCHOR: mercury_arq_inline_ok]
// Tests [@ANCHOR: mercury_arq_floor_poll_every]
// Tests [@ANCHOR: mercury_arq_rx_round_declared]
// Tests [@ANCHOR: mercury_arq_my_ctl_air]
// Tests [@ANCHOR: mercury_arq_my_ctl_d]
// Tests [@ANCHOR: mercury_arq_poll_k]
// Tests [@ANCHOR: mercury_arq_ack_can_carry]
// Tests [@ANCHOR: mercury_arq_offer_both]
// Tests [@ANCHOR: mercury_arq_fall_back_unconfirmed]
// Tests [@ANCHOR: mercury_arq_s_settle_probe]
// Tests [@ANCHOR: mercury_arq_s_answer_both]
// Tests [@ANCHOR: mercury_arq_s_watch]
// Tests [@ANCHOR: mercury_arq_choose_level]
// Tests [@ANCHOR: mercury_arq_measure_level]
// Tests [@ANCHOR: mercury_arq_level_goodput]
// Tests [@ANCHOR: mercury_arq_inline_poll]
// Tests [@ANCHOR: mercury_arq_send_poll_ex]
// Tests [@ANCHOR: mercury_arq_bind_rx]
// Tests [@ANCHOR: mercury_arq_take_reading]
// Tests [@ANCHOR: mercury_arq_seed_snr]
// Tests [@ANCHOR: mercury_arq_tx_mode]
// Tests [@ANCHOR: mercury_arq_rx_mode]
// Tests [@ANCHOR: mercury_arq_piece]
// Tests [@ANCHOR: mercury_arq_mode_is_psk]
// Tests [@ANCHOR: mercury_arq_mode_is_control]
// Tests [@ANCHOR: mercury_arq_fill_room]
// Tests [@ANCHOR: mercury_arq_unsensed_round_ms]
// Tests [@ANCHOR: mercury_arq_ctl_mode]
// Tests [@ANCHOR: mercury_arq_best_level]
// Tests [@ANCHOR: mercury_arq_s_probe_want]
// Tests [@ANCHOR: mercury_arq_no_marginal_probe]
#[test]
fn ladder_session_runs_fast_at_high_snr_and_on_the_floor_at_low_snr() {
    for (snr, fastest, limit) in [
        (20.0f32, Mode::Qam16c2, 300_000u64),
        (9.0, Mode::Datac17, 600_000),
        (-9.0, Mode::Mfsk, 2_400_000),
    ] {
        let mut s = 3u64;
        let (a, b) = (bytes(&mut s, 4000), bytes(&mut s, 600));
        let mut n = Net::ladder(snr, 0.0, 7);
        n.push(1000, Ev::App(0, a.clone()));
        n.push(1000, Ev::App(1, b.clone()));
        n.run(limit, |n| {
            n.got[1].len() == a.len() && n.got[0].len() == b.len()
        });
        assert_eq!((&n.got[1], &n.got[0]), (&a, &b), "data at {snr} dB");
        assert_eq!(n.collisions, 0);
        assert_eq!(n.c[0].piece(), if snr < -7.0 { 23 } else { 24 });
        // the fastest data mode used is the one this SNR allows
        let data: Vec<Mode> = n
            .sent_modes
            .iter()
            .copied()
            .filter(|&m| !m.is_control())
            .collect();
        let rate = |m: Mode| m.payload() as u64 * 1000 / m.air_ms();
        let top = data.iter().copied().max_by_key(|&m| rate(m)).unwrap();
        assert_eq!(top, fastest, "at {snr} dB: {data:?}");
        assert!(n.c[0].tx_mode().is_some() && n.c[1].rx_mode().is_some());
    }
}

// Tests [@ANCHOR: mercury_arq_level_of_bitrate_code]
// Tests [@ANCHOR: mercury_arq_round_bytes]
#[test]
fn bitrate_codes_name_levels_and_rounds_count_the_session_pieces() {
    assert_eq!(
        [0, 100, 103, 104, 4, 3, 1, 17, 25, 15, 28, 30, 27, 6, 9].map(level_of_bitrate_code),
        [
            Some(0),
            Some(0),
            Some(0),
            Some(1),
            Some(2),
            Some(3),
            Some(4),
            Some(5),
            Some(6),
            Some(1),
            Some(4),
            Some(6),
            Some(6),
            None,
            None
        ]
    );
    // the floor in 23 byte pieces (4 a frame, 2 frames), QAM16C2 in 24 byte ones (49 a frame, 9 frames)
    assert_eq!(round_bytes(13_500, 0), 2 * 4 * 23);
    assert_eq!(round_bytes(13_500, 6), 9 * 49 * 24);
}

// Tests [@ANCHOR: mercury_arq_defer_if_busy]
#[test]
fn defer_if_busy_survives_a_host_time_that_goes_backwards() {
    let mut c = Carousel::new(&Config::floor_only(true, 13_500, 1, 0));
    c.keyed = 1;
    assert!(c.defer_if_busy(T_M, 10_000));
    // An earlier `now` (a late-reported frame, a host clock step) used to underflow `now - held_since`.
    assert!(c.defer_if_busy(T_M, 5_000));
    c.keyed = 2;
    assert!(c.defer_if_busy(T_M, 4_000));
}
