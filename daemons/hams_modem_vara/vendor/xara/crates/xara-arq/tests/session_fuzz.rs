//! A hostile station can send any frame with a valid CRC and any control code at any time. The sessions must not
//! panic whatever arrives, in whatever state, interleaved with host calls.
use std::panic::catch_unwind;
use xara_arq::fm;
use xara_arq::hf;
use xara_arq::time::SECOND;
use xara_phy::fm::level::{FmBandwidth, Record as FmRecord};
use xara_phy::hf::ctrl::{Fmt, NUM_CODES};
use xara_phy::hf::level::Bandwidth;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

fn hf_drive(bw: Bandwidth, seed: u64, steps: usize) {
    let mut rng = Rng(seed | 1);
    let mut cfg = hf::Config::new(bw, "N0CALL");
    cfg.seed = seed;
    cfg.p2p = rng.below(2) == 0;
    let mut s = hf::Session::new(cfg);
    let mut now = SECOND;
    let mut listen: Option<hf::Listen> = None;
    for _ in 0..steps {
        now += (rng.below(40) as i64) * SECOND / 10;
        while let Some(o) = s.pop() {
            match o {
                hf::Output::Listen(l) => listen = Some(l),
                hf::Output::Tx(_) if rng.below(8) != 0 => s.on_tx_done(now),
                _ => {}
            }
        }
        match rng.below(12) {
            0 => s.connect(now, None, "N1CALL"),
            1 => {
                let n = rng.below(3000);
                s.send(now, &rng.bytes(n))
            }
            2 => s.disconnect(now),
            3 => s.abort(now),
            4 => s.drop_link(),
            5..=7 => {
                let codes: Vec<u32> = match &listen {
                    Some(l) if rng.below(4) != 0 => l.codes.clone(),
                    _ => (1..=NUM_CODES as u32).collect(),
                };
                if codes.is_empty() {
                    continue;
                }
                let code = codes[rng.below(codes.len())];
                let fmt = Fmt::ALL[rng.below(Fmt::ALL.len())];
                let hits = rng.below(40);
                let t_end = now - (rng.below(3) as i64 - 1) * SECOND;
                s.on_ctrl(now, hf::CtrlIn { code, fmt, hits, snr_norm: (rng.below(60) as f64) - 20.0, t_end });
            }
            8..=10 => {
                let level = match &listen {
                    Some(l) if !l.levels.is_empty() => l.levels[rng.below(l.levels.len())],
                    _ => bw.levels().nth(rng.below(8)).unwrap(),
                };
                let flen = bw.level(level).frame_bytes() as usize;
                let n = match &listen {
                    Some(l) if rng.below(4) != 0 => l.nframes,
                    _ => 1 + rng.below(2),
                };
                let frames = (0..n)
                    .map(|_| {
                        let len = if rng.below(6) == 0 { rng.below(flen * 2) } else { flen };
                        hf::FrameIn { ok: rng.below(5) != 0, bytes: rng.bytes(len), snr_db: rng.below(30) as f64 }
                    })
                    .collect();
                s.on_data(now, hf::DataIn { level, frames, t_end: now });
            }
            _ => s.poll(now),
        }
        s.poll(now);
    }
}

fn fm_drive(bw: FmBandwidth, seed: u64, steps: usize) {
    let mut rng = Rng(seed | 1);
    let mut cfg = fm::Config::new(bw, "N0CALL");
    cfg.seed = seed;
    let mut s = fm::Session::new(cfg);
    let mut now = SECOND;
    let mut listen: Option<fm::Listen> = None;
    let records: Vec<FmRecord> = (0..64).filter_map(FmRecord::from_index).collect();
    for _ in 0..steps {
        now += (rng.below(40) as i64) * SECOND / 10;
        while let Some(o) = s.pop() {
            match o {
                fm::Output::Listen(l) => listen = Some(l),
                fm::Output::Tx(_) if rng.below(8) != 0 => s.on_tx_done(now),
                _ => {}
            }
        }
        match rng.below(12) {
            0 => {
                let vias: Vec<String> = (0..rng.below(3)).map(|i| format!("V{i}CALL")).collect();
                s.connect(now, None, "N1CALL", &vias);
            }
            1 => {
                let n = rng.below(3000);
                s.send(now, &rng.bytes(n))
            }
            2 => s.disconnect(now),
            3 => s.abort(now),
            4 => s.drop_link(),
            5 | 6 => {
                let code = 1 + rng.below(26) as u32;
                s.on_ctrl(now, fm::CtrlIn { code, lead_row: rng.below(8) as u8, t_end: now });
            }
            7 => {
                let n = rng.below(40);
                s.on_record0(now, &rng.bytes(n), rng.below(30) as f64);
            }
            8..=10 => {
                let record = records[rng.below(records.len())];
                let n = listen.as_ref().map_or(1, |l| l.nframes.max(1));
                let frames = (0..n)
                    .map(|_| {
                        let n = rng.below(200);
                        fm::FrameIn { ok: rng.below(5) != 0, bytes: rng.bytes(n), snr_db: 5.0 }
                    })
                    .collect();
                s.on_data(now, fm::DataIn { record, frames, t_end: now });
            }
            _ => s.poll(now),
        }
        s.poll(now);
    }
}

fn many(name: &str, f: impl Fn(u64) + std::panic::RefUnwindSafe) {
    let mut seen = std::collections::BTreeMap::<String, u64>::new();
    for seed in 1..=1500u64 {
        if let Err(e) = catch_unwind(|| f(seed)) {
            seen.entry(panic_text(e)).or_insert(seed);
        }
    }
    assert!(seen.is_empty(), "{name}: {seen:#?}");
}

#[test]
fn hf_session_survives_hostile_input() {
    for bw in Bandwidth::ALL.into_iter().chain([Bandwidth::Sat]) {
        many(&format!("{bw:?}"), |seed| hf_drive(bw, seed, 400));
    }
}

#[test]
fn fm_session_survives_hostile_input() {
    for bw in [FmBandwidth::Narrow, FmBandwidth::Wide] {
        many(&format!("{bw:?}"), |seed| fm_drive(bw, seed, 400));
    }
}
