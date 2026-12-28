// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4/FST4W receiver tests with our own transmitter and simulated white noise.
use ham_digital_modes::fst4::{self, rx::Mode};

pub(crate) fn lcg(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
}

/// Unit-variance Gaussian noise (Box-Muller).
pub(crate) fn gauss(state: &mut u64) -> f64 {
    let (a, b) = (lcg(state), lcg(state));
    (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
}

/// A T/R period of audio with the signal at `snr_db` (in 2500 Hz) in white noise.
pub(crate) fn noisy(tx: &[f32], snr_db: f64, seed: u64) -> Vec<f32> {
    // Signal amplitude 1 (power 1/2); noise power per sample for the stated SNR in 2500 Hz out of 6000 Hz.
    let sigma = (0.5 * (6000.0 / 2500.0) / 10f64.powf(snr_db / 10.0)).sqrt();
    let mut rng = seed;
    tx.iter()
        .map(|&x| x + (sigma * gauss(&mut rng)) as f32)
        .collect()
}

fn tx_fst4(text: &str, period: u32, f0: f64) -> Vec<f32> {
    fst4::transmission(&fst4::tones(text).unwrap(), period, f0).unwrap()
}

fn tx_fst4w(text: &str, period: u32, f0: f64) -> Vec<f32> {
    fst4::transmission(&fst4::tones_wspr(text).unwrap(), period, f0).unwrap()
}

/// Delay (or advance, if negative) audio by `seconds`.
fn shifted(a: &[f32], seconds: f64) -> Vec<f32> {
    let k = (seconds * 12000.0).round() as i64;
    (0..a.len() as i64)
        .map(|i| {
            let j = i - k;
            if (0..a.len() as i64).contains(&j) {
                a[j as usize]
            } else {
                0.0
            }
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: fst4_decode]
// Tests [@ANCHOR: fst4_record_spectrum]
// Tests [@ANCHOR: fst4_candidates]
// Tests [@ANCHOR: fst4_downsample]
// Tests [@ANCHOR: fst4_sync_references]
// Tests [@ANCHOR: fst4_sync_search]
// Tests [@ANCHOR: fst4_symbol_correlations]
// Tests [@ANCHOR: fst4_bit_metrics]
// Tests [@ANCHOR: fst4_data_llrs]
fn decodes_a_clean_signal_in_every_period_up_to_120_seconds() {
    for (period, f0, text) in [
        (15u32, 1500.0, "K1ABC W9XYZ EN34"),
        (30, 1203.4, "CQ DX K1ABC FN42"),
        (60, 2310.77, "W9XYZ K1ABC -15"),
        (120, 987.5, "K1ABC W9XYZ RR73"),
    ] {
        let baud = 12000.0 / fst4::symbol_samples(period).unwrap() as f64;
        let d = fst4::rx::decode(
            &tx_fst4(text, period, f0),
            period,
            Mode::Fst4,
            500.0,
            3000.0,
        );
        assert_eq!(d.len(), 1, "{period}: {d:?}");
        assert_eq!(d[0].text, text);
        assert!(
            (d[0].freq_hz - f0).abs() < baud / 16.0,
            "{period}: {} vs {f0}",
            d[0].freq_hz
        );
        assert!(d[0].dt_s.abs() < 0.05, "{period}: dt {}", d[0].dt_s);
        assert!(
            d[0].snr_db > 0.0,
            "a clean signal is strong: {}",
            d[0].snr_db
        );
    }
}

#[test]
// Tests [@ANCHOR: fst4_decode]
// Tests [@ANCHOR: fst4_tone_snr]
fn decodes_in_noise_and_reports_the_signal_to_noise_ratio() {
    // Our receiver (belief propagation, no ordered-statistics step) decodes nine in ten at about -26 dB in 60 s and -18.5 dB in 15 s;
    // the levels here leave a margin.
    for (period, snr, text) in [
        (15u32, -15.0, "K1ABC W9XYZ EN34"),
        (60, -23.0, "CQ K1ABC FN42"),
    ] {
        let tx = tx_fst4(text, period, 1400.0);
        let mut got = 0;
        for seed in 0..6 {
            let d = fst4::rx::decode(
                &noisy(&tx, snr, 500 + seed),
                period,
                Mode::Fst4,
                1000.0,
                2000.0,
            );
            if let Some(m) = d.iter().find(|m| m.text == text) {
                got += 1;
                assert!(
                    (m.snr_db as f64 - snr).abs() < 3.0,
                    "{period}: reported {} for {snr}",
                    m.snr_db
                );
            }
            assert!(d.iter().all(|m| m.text == text), "{d:?}");
        }
        assert!(got >= 5, "period {period} at {snr} dB: {got} of 6");
    }
}

#[test]
// Tests [@ANCHOR: fst4_decode]
fn ordered_statistics_decoding_extends_the_reach_to_minus_27_db_in_60_seconds() {
    // Belief propagation alone decodes one in eight at this level with these noise seeds; with the ordered-statistics step five in eight.
    let tx = tx_fst4("K1ABC W9XYZ EN34", 60, 1500.0);
    let got = (0..8)
        .filter(|&seed| {
            fst4::rx::decode(
                &noisy(&tx, -27.0, 1000 + seed),
                60,
                Mode::Fst4,
                1000.0,
                2000.0,
            )
            .iter()
            .any(|m| m.text == "K1ABC W9XYZ EN34")
        })
        .count();
    assert!(got >= 4, "{got} of 8");
}

#[test]
// Tests [@ANCHOR: fst4_decode]
fn decodes_with_a_late_start_and_two_signals_at_once() {
    let a = tx_fst4("K1ABC W9XYZ EN34", 30, 1100.0);
    let b = shifted(&tx_fst4("G4ABC K1ABC -07", 30, 1500.0), 0.8);
    let mix: Vec<f32> = a.iter().zip(&b).map(|(x, y)| 0.7 * x + 0.7 * y).collect();
    let mut d = fst4::rx::decode(&noisy(&mix, -12.0, 5), 30, Mode::Fst4, 800.0, 2000.0);
    d.sort_by(|x, y| x.freq_hz.partial_cmp(&y.freq_hz).unwrap());
    assert_eq!(d.len(), 2, "{d:?}");
    assert_eq!(d[0].text, "K1ABC W9XYZ EN34");
    assert_eq!(d[1].text, "G4ABC K1ABC -07");
    assert!(
        d[0].dt_s.abs() < 0.05 && (d[1].dt_s - 0.8).abs() < 0.05,
        "{} {}",
        d[0].dt_s,
        d[1].dt_s
    );
}

#[test]
// Tests [@ANCHOR: fst4_decode]
fn fst4w_beacons_decode_and_do_not_decode_as_fst4() {
    for (period, snr, text) in [
        (15u32, -14.0, "K1ABC FN42 37"),
        (60, -22.0, "JA1ABC PM95 23"),
    ] {
        let tx = tx_fst4w(text, period, 1550.0);
        let mut got = 0;
        for seed in 0..4 {
            let a = noisy(&tx, snr, 900 + seed);
            got += fst4::rx::decode(&a, period, Mode::Fst4w, 1000.0, 2000.0)
                .iter()
                .any(|m| m.text == text) as usize;
            assert!(fst4::rx::decode(&a, period, Mode::Fst4, 1000.0, 2000.0).is_empty());
        }
        assert!(got >= 3, "period {period}: {got} of 4");
    }
}

#[test]
// Tests [@ANCHOR: fst4_decode]
fn noise_alone_and_odd_inputs_decode_to_nothing() {
    for period in [15u32, 60] {
        for seed in 0..3 {
            let a = noisy(&vec![0.0; period as usize * 12000], -30.0, seed);
            // (the "signal" is zero, so this is noise of the amplitude a -30 dB signal would have)
            let d = fst4::rx::decode(&a, period, Mode::Fst4, 500.0, 3000.0);
            assert!(d.is_empty(), "period {period} seed {seed}: {d:?}");
            assert!(fst4::rx::decode(&a, period, Mode::Fst4w, 500.0, 3000.0).is_empty());
        }
    }
    assert!(fst4::rx::decode(&[0.0; 1000], 15, Mode::Fst4, 500.0, 3000.0).is_empty());
    assert!(fst4::rx::decode(&[], 15, Mode::Fst4, 500.0, 3000.0).is_empty());
    // Audio that is not numbers must not panic.
    let _ = fst4::rx::decode(&vec![f32::NAN; 180000], 15, Mode::Fst4, 500.0, 3000.0);
    let _ = fst4::rx::decode(&vec![f32::INFINITY; 180000], 15, Mode::Fst4w, 500.0, 3000.0);
    assert!(fst4::rx::decode(&[0.0; 120000], 10, Mode::Fst4, 500.0, 3000.0).is_empty());
    assert!(fst4::rx::decode(&[0.0; 120000], 15, Mode::Fst4, 3000.0, 500.0).is_empty());
}
