// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 fast-fading metric: against WSJT-X's own (fixture from tools/q65_oracle/q65_ff_vectors) and on audio whose every symbol fades
//! independently.
use super::q65_common::Rng;
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{
    decode_audio_fading, symbol_likelihoods_fading, FadingModel, SearchParams,
};
use ham_digital_modes::q65::{channel_tones, samples_per_symbol};

/// The energies tools/q65_oracle/q65_ff_vectors.c makes: a congruential generator plus a peak at the centre of tone (7 n) mod 64.
fn made_up_energies(sub: usize) -> Vec<f32> {
    let per_tone = 1usize << sub;
    let per_sym = 64 * (2 + per_tone);
    let mut state = 12345u32;
    let mut e: Vec<f32> = (0..per_sym * 63)
        .map(|_| {
            state = state.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            0.1 + ((state >> 8) & 0xfff) as f32 / 400.0
        })
        .collect();
    for n in 0..63 {
        e[n * per_sym + 64 + ((7 * n) % 64) * per_tone] += 20.0;
    }
    e
}

#[test]
// Tests [@ANCHOR: q65_symbol_likelihoods_fading]
fn fast_fading_metric_matches_wsjtx() {
    let text = include_str!("../fixtures/q65/fast_fading.txt");
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let mut cases = 0;
    while let Some(head) = lines.next() {
        let f: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(f[0], "case");
        let sub: usize = f[1].parse().unwrap();
        let b90ts: f64 = f[2].parse().unwrap();
        let model = if f[3] == "0" {
            FadingModel::Gaussian
        } else {
            FadingModel::Lorentzian
        };
        let _es_no: f64 = lines.next().unwrap().trim().parse().unwrap();
        let like = symbol_likelihoods_fading(
            &made_up_energies(sub),
            (b'A' + sub as u8) as char,
            b90ts,
            model,
        )
        .unwrap();
        for (row, sym) in [0usize, 1, 2, 62].into_iter().enumerate() {
            let want: Vec<f64> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|x| x.parse().unwrap())
                .collect();
            let sum: f64 = like[sym].iter().sum();
            for t in 0..64 {
                let got = like[sym][t] / sum;
                assert!(
                    (got - want[t]).abs() < 2e-4 + 2e-3 * want[t],
                    "case {head} symbol {sym} tone {t}: {got} vs {}",
                    want[t]
                );
            }
            let _ = row;
        }
        cases += 1;
    }
    assert_eq!(cases, 6);
}

#[test]
fn fast_fading_metric_refuses_bad_input() {
    let e = made_up_energies(0);
    assert!(symbol_likelihoods_fading(&e[1..], 'A', 1.0, FadingModel::Gaussian).is_none());
    assert!(symbol_likelihoods_fading(&e, 'F', 1.0, FadingModel::Gaussian).is_none());
    assert!(symbol_likelihoods_fading(&e, 'A', 0.0, FadingModel::Gaussian).is_none());
}

/// A transmission whose every symbol has its own Rayleigh gain and phase (a Doppler spread about the keying rate), plus white noise.
fn fading_audio(text: &str, f0: f64, period: u32, snr_db: f64, seed: u64) -> Vec<f32> {
    let nsps = samples_per_symbol(period).unwrap();
    let tones = channel_tones(&pack77(text).unwrap());
    let mut r = Rng(seed | 1);
    let mut out = vec![0f32; period as usize * 12_000];
    let start = if period <= 30 { 6_000 } else { 12_000 };
    let baud = 12_000.0 / nsps as f64;
    let mut phase = 0.0f64;
    for (j, &t) in tones.iter().enumerate() {
        let (gr, gi) = (r.gauss(), r.gauss());
        let (g_re, g_im) = (
            gr * std::f64::consts::FRAC_1_SQRT_2,
            gi * std::f64::consts::FRAC_1_SQRT_2,
        );
        let dphi = std::f64::consts::TAU * (f0 + f64::from(t) * baud) / 12_000.0;
        for n in 0..nsps {
            let (s, c) = phase.sin_cos();
            out[start + j * nsps + n] = (g_re * c - g_im * s) as f32;
            phase += dphi;
        }
        phase %= std::f64::consts::TAU;
    }
    let sigma = (0.5 * 6000.0 / (2500.0 * 10f64.powf(snr_db / 10.0))).sqrt();
    for v in out.iter_mut() {
        *v += (sigma * r.gauss()) as f32;
    }
    out
}

#[test]
// Tests [@ANCHOR: q65_decode_audio_fading]
// Tests [@ANCHOR: q65_bin_energies]
// Tests [@ANCHOR: q65_decode_with]
fn decodes_symbol_by_symbol_fading_signal() {
    let msg = "K1ABC W9XYZ EN37";
    let want = pack77(msg).unwrap();
    let mut ok = 0;
    for seed in 1..=4u64 {
        let audio = fading_audio(msg, 1500.0, 60, -12.0, seed * 7919);
        let d = decode_audio_fading(
            &audio,
            &SearchParams {
                period_s: 60,
                submode: 'A',
                f_min_hz: 1400.0,
                f_max_hz: 1600.0,
                dt_max_s: 1.0,
            },
            1.0,
            FadingModel::Gaussian,
        );
        if d.iter().any(|m| m.bits77 == want) {
            ok += 1;
        }
    }
    assert!(ok >= 3, "decoded {ok} of 4");
}
