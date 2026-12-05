//! Every level of every mode (HF 500, 2300, 2750, SAT, FM narrow and wide) through white noise:
//! the frame decodes 3 dB above the level's table threshold and does not decode 6 dB below it,
//! so each level's modulation and code are the ones the table names and no level decodes by accident.
mod common;

use common::{Rng, random_frame};
use xara_phy::hf::level::{Bandwidth, Record};
use xara_phy::hf::rx::receiver::{Event, Receiver};
use xara_phy::hf::tx::Modulator;

const FS: f64 = 48000.0;
const SIG_RMS: f64 = 0.12;

/// Frames out of `trials` that decode at `snr_db` (white noise, SNR in 3 kHz).
fn decoded(bw: Bandwidth, rec: Record, snr_db: f64, trials: usize) -> usize {
    let m = Modulator::new(bw);
    let sigma = (SIG_RMS * SIG_RMS * (FS / 2.0 / 3000.0) / 10f64.powf(snr_db / 10.0)).sqrt();
    let mut rng = Rng::new(5000 + rec.get() as u64 * 101 + ((snr_db + 100.0) * 10.0) as u64);
    let mut ok = 0;
    for _ in 0..trials {
        let frame = random_frame(&mut rng, bw.level(rec).frame_bytes() as usize);
        let t = m.transmission(rec, &[&frame], &mut |n| rng.below(n));
        let rms = (t.iter().map(|v| v * v).sum::<f64>() / t.len() as f64).sqrt();
        let mut x = vec![0.0; 24000];
        x.extend(t.iter().map(|v| v / (rms + 1e-12) * SIG_RMS));
        x.extend(vec![0.0; 24000]);
        let x: Vec<f64> = x.iter().map(|v| v + sigma * rng.gauss()).collect();
        let mut rx = Receiver::new(bw, &[rec], 1, None);
        let mut ev: Vec<Event> = x.chunks(480).flat_map(|b| rx.feed(b)).collect();
        ev.extend(rx.flush());
        ok += usize::from(ev.iter().any(|e| matches!(e, Event::Frame(f) if f.frame.ok && f.frame.bytes == frame)));
    }
    ok
}

use xara_phy::call::call_hash;
use xara_phy::fm::frame::{Trailer, build_data};
use xara_phy::fm::level::{FmBandwidth, Record as FmRecord};
use xara_phy::fm::rx::receiver::{Event as FmEvent, Receiver as FmReceiver};
use xara_phy::fm::tx::{Modulator as FmModulator, TxOptions};

fn fm_decoded(bw: FmBandwidth, idx: usize, snr_db: f64, trials: usize) -> usize {
    let m = FmModulator::new(bw);
    let key = call_hash(b"N1CALL");
    let rec = FmRecord::from_index(idx).unwrap();
    let sigma = (SIG_RMS * SIG_RMS * (FS / 2.0 / 3000.0) / 10f64.powf(snr_db / 10.0)).sqrt();
    let mut rng = Rng::new(7000 + idx as u64 * 101 + ((snr_db + 100.0) * 10.0) as u64);
    let mut ok = 0;
    for _ in 0..trials {
        let len = bw.level(rec).frame_bytes();
        let data = rng.bytes(len - 10);
        let frame = build_data(rec, len, &data, false, 3, false, Trailer { lead_report: 5, level: 0, chain_snr: None });
        let t = m.transmission(rec, key, &[&frame], 2, TxOptions { drive_db: -5.0, pre_signal: false }, &mut |n| {
            rng.below(n)
        });
        let rms = (t.iter().map(|v| v * v).sum::<f64>() / t.len() as f64).sqrt();
        let mut x = vec![0.0; 12000];
        x.extend(t.iter().map(|v| v / (rms + 1e-12) * SIG_RMS));
        x.extend(vec![0.0; 12000]);
        let x: Vec<f64> = x.iter().map(|v| v + sigma * rng.gauss()).collect();
        let mut rx = FmReceiver::new(bw, key, &[rec], 1);
        let mut ev: Vec<FmEvent> = x.chunks(480).flat_map(|b| rx.feed(b)).collect();
        ev.extend(rx.flush());
        ok += usize::from(ev.iter().any(|e| matches!(e, FmEvent::Frame(f) if f.ok && f.bytes == frame)));
    }
    ok
}

const TRIALS: usize = 3;
const FLOOR_TRIALS: usize = 2;

fn hf_levels(bw: Bandwidth) {
    for rec in bw.levels() {
        let thr = f64::from(bw.level(rec).snr_thr_db);
        assert_eq!(decoded(bw, rec, thr + 3.0, TRIALS), TRIALS, "{} L{rec} at thr+3", bw.name());
        assert_eq!(decoded(bw, rec, thr - 6.0, FLOOR_TRIALS), 0, "{} L{rec} at thr-6", bw.name());
    }
}

fn fm_levels(bw: FmBandwidth) {
    for idx in 1..=bw.num_levels() {
        let thr = f64::from(bw.level(FmRecord::from_index(idx).unwrap()).snr_thr_db);
        assert_eq!(fm_decoded(bw, idx, thr + 3.0, TRIALS), TRIALS, "{bw:?} L{idx} at thr+3");
        assert_eq!(fm_decoded(bw, idx, thr - 6.0, FLOOR_TRIALS), 0, "{bw:?} L{idx} at thr-6");
    }
}

#[test]
fn hf_500_levels_follow_their_thresholds() {
    hf_levels(Bandwidth::Hz500);
}

#[test]
fn hf_2300_levels_follow_their_thresholds() {
    hf_levels(Bandwidth::Hz2300);
}

#[test]
fn hf_2750_levels_follow_their_thresholds() {
    hf_levels(Bandwidth::Hz2750);
}

#[test]
fn sat_levels_follow_their_thresholds() {
    hf_levels(Bandwidth::Sat);
}

#[test]
fn fm_narrow_levels_follow_their_thresholds() {
    fm_levels(FmBandwidth::Narrow);
}

#[test]
fn fm_wide_levels_follow_their_thresholds() {
    fm_levels(FmBandwidth::Wide);
}
