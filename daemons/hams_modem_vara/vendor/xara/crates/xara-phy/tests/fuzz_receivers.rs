// SPDX-License-Identifier: AGPL-3.0-or-later
//! Robustness: the receivers take audio a remote station controls. Whatever the samples (noise, clipping, NaN,
//! infinities, a real transmission cut, doubled or glitched, any chunk size), `feed` and `flush` must return.
mod common;

use common::Rng;
use xara_phy::hf::level::Bandwidth;
use xara_phy::hf::rx::receiver::Receiver as HfReceiver;
use xara_phy::hf::tx::Modulator;

fn wild(rng: &mut Rng, n: usize) -> Vec<f64> {
    let amp = [1e-9, 0.01, 0.3, 1.0, 50.0, 1e12][rng.below(6) as usize];
    let mut x: Vec<f64> = (0..n).map(|_| amp * rng.gauss()).collect();
    for _ in 0..rng.below(4) {
        let a = rng.below(n as u32) as usize;
        let len = (rng.below(2000) as usize).min(n - a);
        let v = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE, 0.0][rng.below(6) as usize];
        x[a..a + len].fill(v);
    }
    x
}

fn glitch(rng: &mut Rng, mut x: Vec<f64>) -> Vec<f64> {
    for _ in 0..rng.below(4) {
        let a = rng.below(x.len() as u32) as usize;
        match rng.below(4) {
            0 => drop(x.drain(a..(a + 480).min(x.len()))),
            1 => {
                let ins = vec![0.0; 480];
                x.splice(a..a, ins);
            }
            2 => x.truncate(a),
            _ => x[a] = f64::NAN,
        }
        if x.is_empty() {
            x.push(0.0);
        }
    }
    x
}

fn feed_all<E>(x: &[f64], rng: &mut Rng, mut feed: impl FnMut(&[f64]) -> Vec<E>, flush: impl FnOnce() -> Vec<E>) {
    let mut i = 0;
    while i < x.len() {
        let n = ([1, 7, 480, 4096][rng.below(4) as usize]).min(x.len() - i);
        feed(&x[i..i + n]);
        feed(&[]);
        i += n;
    }
    flush();
}

#[test]
fn hf_receiver_survives_hostile_audio() {
    let mut rng = Rng::new(0xF00D);
    for bw in Bandwidth::ALL {
        let m = Modulator::new(bw);
        let levels: Vec<_> = bw.levels().collect();
        for round in 0..12u32 {
            let rec = levels[(round as usize * 5) % levels.len()];
            let frame = common::random_frame(&mut rng, bw.level(rec).frame_bytes() as usize);
            let mut x = vec![0.0; 12000];
            x.extend(m.transmission(rec, &[&frame], &mut |n| rng.below(n)));
            x.extend(wild(&mut rng, 6000));
            let x = if round % 3 == 0 { wild(&mut rng, 80_000) } else { glitch(&mut rng, x) };
            let mut rx = HfReceiver::new(bw, &levels, 2, None);
            let mut r2 = Rng::new(u64::from(round) + 1);
            let rxp = std::cell::RefCell::new(&mut rx);
            feed_all(&x, &mut r2, |b| rxp.borrow_mut().feed(b), || rxp.borrow_mut().flush());
        }
    }
}

#[test]
fn hf_sat_receiver_survives_hostile_audio() {
    let mut rng = Rng::new(0x5A7);
    let bw = Bandwidth::Sat;
    let m = Modulator::new(bw);
    let levels: Vec<_> = bw.levels().collect();
    for round in 0..8u32 {
        let rec = levels[round as usize % levels.len()];
        let frame = common::random_frame(&mut rng, bw.level(rec).frame_bytes() as usize);
        let mut x = vec![0.0; 12000];
        x.extend(m.transmission(rec, &[&frame], &mut |n| rng.below(n)));
        let x = if round % 3 == 0 { wild(&mut rng, 60_000) } else { glitch(&mut rng, x) };
        let mut rx = HfReceiver::new(bw, &levels, 2, None);
        let mut r2 = Rng::new(u64::from(round) + 9);
        let rxp = std::cell::RefCell::new(&mut rx);
        feed_all(&x, &mut r2, |b| rxp.borrow_mut().feed(b), || rxp.borrow_mut().flush());
    }
}

#[test]
fn fm_receiver_survives_hostile_audio() {
    use xara_phy::call::call_hash;
    use xara_phy::fm::ctrl::{Codebook, Side, frame_audio};
    use xara_phy::fm::frame::{Trailer, build_data};
    use xara_phy::fm::level::{FmBandwidth, Record};
    use xara_phy::fm::rx::receiver::Receiver;
    use xara_phy::fm::tx::{Modulator, TxOptions};

    let mut rng = Rng::new(0xFA11);
    let key = call_hash(b"N1CALL");
    let cb = Codebook::for_link(b"N0CALL", b"N1CALL");
    let codes: Vec<u32> = (1..=24).collect();
    for bw in [FmBandwidth::Narrow, FmBandwidth::Wide] {
        let m = Modulator::new(bw);
        let recs: Vec<Record> = (1..17).filter_map(Record::from_index).collect();
        for round in 0..12u32 {
            let rec = recs[(round as usize * 3) % recs.len()];
            let len = bw.level(rec).frame_bytes();
            let data = rng.bytes(len.min(300));
            let f = build_data(rec, len, &data, false, 3, false, Trailer { lead_report: 1, level: 0, chain_snr: None });
            let mut x = vec![0.0; 12000];
            x.extend(frame_audio(&cb, 1 + round % 24, 5, -5.0));
            x.extend(vec![0.0; 9000]);
            x.extend(m.transmission(rec, key, &[&f], 1, TxOptions { drive_db: -5.0, pre_signal: false }, &mut |n| {
                rng.below(n)
            }));
            let x = if round % 3 == 0 { wild(&mut rng, 100_000) } else { glitch(&mut rng, x) };
            let mut rx = Receiver::new(bw, key, &recs, 2);
            rx.set_ctrl(Side::Source, Some(cb.clone()), &codes);
            let mut r2 = Rng::new(u64::from(round) + 3);
            let rxp = std::cell::RefCell::new(&mut rx);
            feed_all(&x, &mut r2, |b| rxp.borrow_mut().feed(b), || rxp.borrow_mut().flush());
        }
    }
}
