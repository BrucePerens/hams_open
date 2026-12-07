// SPDX-License-Identifier: AGPL-3.0-or-later
//! Multi-symbol coherent soft metrics in the FT8/FT4 receiver: lone signals near the decoding
//! threshold, decoded counts per SNR.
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

/// Decodes out of 20 the receiver without coherent metrics managed: 16 at -19 dB FT8, 0 at -17 dB FT4.
const FT8_MIN: usize = 18;
const FT4_MIN: usize = 1;

const MSG: &str = "CQ K1ABC FN42";

/// Lone signals at `snr`, `trials` of them with different noise, tone-0 frequency and offset;
/// how many decode.
fn lone(ft8: bool, snr: f64, trials: u64) -> usize {
    (0..trials)
        .filter(|&sd| {
            let f0 = 600.0 + 150.0 * (sd % 9) as f64 + 0.37 * sd as f64;
            let t0 = 0.55 + 0.013 * sd as f64;
            let sigs = [(MSG, f0, t0, snr)];
            let d: Vec<String> = if ft8 {
                let d = ft8_rx::decode(&ft8_slot(&sigs, 100 + sd), 200.0, 3000.0);
                d.into_iter().map(|d| d.text).collect()
            } else {
                let d = ft4_rx::decode(&ft4_slot(&sigs, 100 + sd), 200.0, 3000.0);
                d.into_iter().map(|d| d.text).collect()
            };
            d.iter().any(|t| t == MSG)
        })
        .count()
}

#[test]
// Tests [@ANCHOR: ftx_rx_amps_complex]
// Tests [@ANCHOR: ftx_rx_refine_freq]
// Tests [@ANCHOR: ftx_rx_llr_coherent]
#[ignore = "slow (about 3 min in a debug build); run with --ignored; the 3-trial smoke test covers the same path in the gate"]
fn ft8_threshold_signals_decode() {
    let n = lone(true, -19.0, 20);
    assert!(n >= FT8_MIN, "FT8 at -19 dB: {n}/20");
}

#[test]
// Tests [@ANCHOR: ftx_rx_amps_complex]
// Tests [@ANCHOR: ftx_rx_refine_freq]
// Tests [@ANCHOR: ftx_rx_llr_coherent]
fn ft8_threshold_signals_decode_smoke() {
    // Fast stand-in for the 20-trial test above: same seeds 0..3, same SNR.
    let n = lone(true, -19.0, 3);
    assert!(n >= 2, "FT8 at -19 dB: {n}/3");
}

#[test]
// Tests [@ANCHOR: ftx_rx_llr_coherent]
fn ft4_threshold_signals_decode() {
    let n = lone(false, -17.0, 20);
    assert!(n >= FT4_MIN, "FT4 at -17 dB: {n}/20");
}

/// Decode counts per SNR: `FTX_SWEEP_TRIALS=20 cargo test --release --test integration ftx_coherent:: -- --ignored --nocapture`.
#[test]
#[ignore]
fn lone_signal_sweep() {
    let trials: u64 = std::env::var("FTX_SWEEP_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    for (ft8, snrs) in [
        (true, [-18.0, -19.0, -20.0, -21.0, -22.0]),
        (false, [-14.0, -15.0, -16.0, -17.0, -18.0]),
    ] {
        let t = std::time::Instant::now();
        let mut row = String::from(if ft8 { "FT8" } else { "FT4" });
        for snr in snrs {
            row += &format!("  {snr}: {}/{trials}", lone(ft8, snr, trials));
        }
        println!(
            "{row}  {:.1} s/slot",
            t.elapsed().as_secs_f64() / (5 * trials) as f64
        );
    }
}
