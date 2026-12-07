// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY decoder on short, empty and garbage audio: it may find nothing, it may not panic.
use ham_digital_modes::jtty::{self, decode::decode};

fn lcg(seed: &mut u64) -> f32 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*seed >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
}

#[test]
fn short_empty_and_odd_length_audio_decodes_to_nothing() {
    for n in [
        0usize, 1, 383, 384, 385, 5000, 30_000, 30_335, 30_336, 30_337, 31_000, 40_000,
    ] {
        let x = vec![0.1f32; n];
        let _ = decode(&x, 200.0, 3000.0);
        let mut s = 7u64;
        let y: Vec<f32> = (0..n).map(|_| lcg(&mut s)).collect();
        let _ = decode(&y, 200.0, 3000.0);
    }
}

#[test]
fn odd_frequency_ranges_do_not_panic() {
    let mut s = 3u64;
    let y: Vec<f32> = (0..40_000).map(|_| lcg(&mut s)).collect();
    for (lo, hi) in [
        (3000.0, 200.0),
        (-100.0, 100.0),
        (0.0, 1e9),
        (5900.0, 6000.0),
        (7000.0, 9000.0),
        (f64::NAN, 1000.0),
        (200.0, f64::NAN),
        (f64::INFINITY, f64::INFINITY),
        (0.0, 0.0),
    ] {
        let _ = decode(&y, lo, hi);
    }
}

#[test]
// Tests [@ANCHOR: jtty_decode]
// Tests [@ANCHOR: jtty_coarse_candidates]
// Tests [@ANCHOR: jtty_tbcc_decode]
// Tests [@ANCHOR: jtty_decode_frame_at]
fn non_finite_and_clipped_samples_do_not_panic() {
    let sig = jtty::synthesize("CQ K6BP", 1500.0).expect("encodes");
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
        let mut x = sig.clone();
        for i in (0..x.len()).step_by(997) {
            x[i] = bad;
        }
        let _ = decode(&x, 200.0, 3000.0);
    }
    let all_bad = vec![f32::NAN; 40_000];
    let _ = decode(&all_bad, 200.0, 3000.0);
}

#[test]
fn a_signal_cut_short_or_started_late_does_not_panic() {
    let sig = jtty::synthesize("CQ K6BP", 1500.0).expect("encodes");
    for cut in [1usize, 100, sig.len() / 3, sig.len() / 2, sig.len() - 1] {
        let _ = decode(&sig[..cut], 200.0, 3000.0);
        let _ = decode(&sig[cut..], 200.0, 3000.0);
    }
}
