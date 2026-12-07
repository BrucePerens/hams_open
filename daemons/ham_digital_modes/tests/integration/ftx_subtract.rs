// SPDX-License-Identifier: AGPL-3.0-or-later
//! Signal subtraction in the FT8/FT4 receiver: a weak signal close to a strong one, in frequency
//! and time, is found only after the strong one's waveform is removed.
use ham_digital_modes::ft8::{encode_message, synthesize_waveform};
use ham_digital_modes::ftx::{ft4, ft4_rx, ft8_rx};

fn gauss(n: usize, seed: &mut u64) -> Vec<f32> {
    (0..n)
        .map(|_| {
            let mut s = 0.0;
            for _ in 0..12 {
                *seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                s += (*seed >> 40) as f64 / (1u64 << 24) as f64;
            }
            (s - 6.0) as f32
        })
        .collect()
}

/// Amplitude of a signal at `snr` dB in 2500 Hz against unit-variance noise at 12 kHz.
fn amp(snr: f64) -> f64 {
    (2.0 * 2500.0 / 6000.0f64).sqrt() * 10f64.powf(snr / 20.0)
}

/// FT8 slot: each (text, tone-0 Hz, start s, SNR dB) plus noise.
fn ft8_slot(sigs: &[(&str, f64, f64, f64)], seed: u64) -> Vec<f32> {
    let mut x = vec![0.0f32; 15 * 12000];
    for &(m, f0, t0, snr) in sigs {
        let w = synthesize_waveform(&encode_message(m).unwrap(), 12000, f0 as f32).unwrap();
        let s = (t0 * 12000.0) as usize;
        for (i, v) in w.iter().enumerate() {
            x[s + i] += (*v as f64 * amp(snr)) as f32;
        }
    }
    let mut sd = seed;
    for (a, b) in x.iter_mut().zip(gauss(15 * 12000, &mut sd)) {
        *a += b;
    }
    x
}

fn ft4_slot(sigs: &[(&str, f64, f64, f64)], seed: u64) -> Vec<f32> {
    let mut x = vec![0.0f32; 90000];
    for &(m, f0, t0, snr) in sigs {
        let w = ft4::synthesize(m, f0).unwrap();
        let s = (t0 * 12000.0) as usize - ft4::NSPS;
        for (i, v) in w.iter().enumerate() {
            x[s + i] += (*v as f64 * amp(snr)) as f32;
        }
    }
    let mut sd = seed;
    for (a, b) in x.iter_mut().zip(gauss(90000, &mut sd)) {
        *a += b;
    }
    x
}

const STRONG: &str = "CQ K1ABC FN42";
const WEAK: &str = "W9XYZ K6BP -12";

/// Which of the strong and weak message a slot of the pair decodes to, FT8 or FT4. The weak
/// signal is `df` Hz above the strong one's tone 0 (FT4 at twice that, its tone spacing being 3.3x).
fn pair(ft8: bool, strong_snr: f64, weak_snr: f64, df: f64, seed: u64) -> (bool, bool) {
    let texts: Vec<String> = if ft8 {
        let x = ft8_slot(
            &[
                (STRONG, 1000.0, 0.6, strong_snr),
                (WEAK, 1000.0 + df, 0.7, weak_snr),
            ],
            seed,
        );
        ft8_rx::decode(&x, 200.0, 3000.0)
            .into_iter()
            .map(|d| d.text)
            .collect()
    } else {
        let x = ft4_slot(
            &[
                (STRONG, 1000.0, 0.6, strong_snr),
                (WEAK, 1000.0 + 2.0 * df, 0.65, weak_snr),
            ],
            seed,
        );
        ft4_rx::decode(&x, 200.0, 3000.0)
            .into_iter()
            .map(|d| d.text)
            .collect()
    };
    (
        texts.iter().any(|t| t == STRONG),
        texts.iter().any(|t| t == WEAK),
    )
}

#[test]
// Tests [@ANCHOR: ftx_rx_decode]
// Tests [@ANCHOR: ftx_rx_decode_pass]
// Tests [@ANCHOR: ftx_rx_subtract]
// Tests [@ANCHOR: ft8_synthesize_baseband]
// Tests [@ANCHOR: ftx_ft8_tones_from_bits]
// Tests [@ANCHOR: ft8_polar_with_pulse]
// Tests [@ANCHOR: ftx_rx_window_corr]
fn ft8_weak_signal_beside_a_strong_one_is_found() {
    let (s, w) = pair(true, 10.0, -12.0, 12.5, 0);
    assert!(s, "strong FT8 signal");
    assert!(w, "weak FT8 signal 12.5 Hz above a +10 dB one");
}

#[test]
// Tests [@ANCHOR: ftx_rx_decode_pass]
// Tests [@ANCHOR: ftx_rx_subtract]
// Tests [@ANCHOR: ftx_ft4_baseband]
// Tests [@ANCHOR: ftx_ft4_phases]
// Tests [@ANCHOR: ftx_ft4_ramp]
fn ft4_weak_signal_beside_a_strong_one_is_found() {
    let (s, w) = pair(false, 10.0, -12.0, 12.5, 0);
    assert!(s, "strong FT4 signal");
    assert!(w, "weak FT4 signal 25 Hz above a +10 dB one");
}

/// Decode rate of the weak signal against a +10 dB neighbour, per weak SNR and spacing. Slow:
/// `FTX_SWEEP_TRIALS=10 cargo test --release --test integration ftx_subtract:: -- --ignored --nocapture`.
#[test]
#[ignore]
fn weak_beside_strong_sweep() {
    let trials: u64 = std::env::var("FTX_SWEEP_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    for ft8 in [true, false] {
        for df in [12.5, 25.0] {
            let t = std::time::Instant::now();
            let mut row = format!("{} df {df:>4}:", if ft8 { "FT8" } else { "FT4" });
            for weak in [-10.0, -12.0, -14.0, -16.0] {
                let n = (0..trials)
                    .filter(|&sd| pair(ft8, 10.0, weak, df, sd).1)
                    .count();
                row += &format!("  {weak:>4}: {n}/{trials}");
            }
            println!(
                "{row}  {:.1} s/slot",
                t.elapsed().as_secs_f64() / (4 * trials) as f64
            );
        }
    }
}
