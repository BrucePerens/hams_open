// SPDX-License-Identifier: AGPL-3.0-or-later
//! Classic FT8 Fox transmit (DXpedition mode): up to five FT8 signals at once, 60 Hz apart, in one
//! 48 kHz waveform. Protocol facts: docs/references/FOX_SPEC.md. WSJT-X is a test oracle only.

use super::ft8_tones;
use rustfft::{num_complex::Complex64, FftPlanner};

/// Output sample rate, Hz.
pub const RATE: u32 = 48_000;
/// Samples per FT8 symbol at 48 kHz (0.16 s).
const NSPS: usize = 7680;
/// Symbols in an FT8 frame.
const NN: usize = 79;
/// Slot-to-slot spacing, Hz.
const SLOT_STEP_HZ: f64 = 60.0;
/// FT8 tone spacing, Hz.
const TONE_HZ: f64 = 6.25;
/// Length of the zero-padded filter FFT.
const NFFT: usize = 614_400;
/// Width of each raised-cosine filter skirt, Hz.
const SKIRT_HZ: f64 = 50.0;

/// The Fox transmit audio (48 kHz, peak 1.0) for 1 to 5 message texts, slot `n` with its lowest tone at
/// `nfreq + 60 n` Hz. `None` for no messages, more than five, a text that cannot be packed, or a
/// frequency whose filter band falls outside 0 Hz to 24 kHz.
// [@ANCHOR: ftx_fox_waveform]
pub fn waveform(texts: &[&str], nfreq: f64) -> Option<Vec<f32>> {
    if texts.is_empty() || texts.len() > 5 {
        return None;
    }
    let mut wave = vec![0f64; NN * NSPS];
    for (n, text) in texts.iter().enumerate() {
        let tones = ft8_tones(text)?;
        let f0 = nfreq + SLOT_STEP_HZ * n as f64;
        let mut phi = 0f64;
        let mut k = 0;
        for t in tones {
            let dphi = 2.0 * std::f64::consts::PI * (f0 + TONE_HZ * t as f64) / RATE as f64;
            for _ in 0..NSPS {
                phi += dphi;
                wave[k] += phi.sin();
                k += 1;
            }
        }
    }
    normalize(&mut wave);
    filter(&mut wave, texts.len(), nfreq)?;
    normalize(&mut wave);
    Some(wave.into_iter().map(|s| s as f32).collect())
}

// [@ANCHOR: ftx_fox_normalize]
fn normalize(w: &mut [f64]) {
    let peak = w.iter().fold(0f64, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        w.iter_mut().for_each(|s| *s /= peak);
    }
}

/// Band-pass the sum to the occupied band, from half a tone below the lowest slot to half a tone above the
/// top slot's highest tone, with raised-cosine skirts of `SKIRT_HZ` outside it, zero beyond.
// [@ANCHOR: ftx_fox_filter]
fn filter(wave: &mut [f64], slots: usize, nfreq: f64) -> Option<()> {
    let df = RATE as f64 / NFFT as f64;
    let half = NFFT / 2;
    let fa = nfreq - 0.5 * TONE_HZ;
    let fb = nfreq + 7.5 * TONE_HZ + (slots - 1) as f64 * SLOT_STEP_HZ;
    let ia2 = (fa / df).round() as i64;
    let ib1 = (fb / df).round() as i64;
    let ia1 = ia2 - (SKIRT_HZ / df).round() as i64;
    let ib2 = ib1 + (SKIRT_HZ / df).round() as i64;
    if ia1 < 0 || ib2 > half as i64 {
        return None;
    }
    let mut x: Vec<Complex64> = wave.iter().map(|&s| Complex64::new(s, 0.0)).collect();
    x.resize(NFFT, Complex64::new(0.0, 0.0));
    let mut planner = FftPlanner::<f64>::new();
    planner.plan_fft_forward(NFFT).process(&mut x);
    let pi = std::f64::consts::PI;
    for i in 0..=half {
        let gain = if (ia1..=ia2).contains(&(i as i64)) {
            (1.0 + (pi * df * (i as i64 - ia2) as f64 / SKIRT_HZ).cos()) / 2.0
        } else if (ib1..=ib2).contains(&(i as i64)) {
            (1.0 + (pi * df * (i as i64 - ib1) as f64 / SKIRT_HZ).cos()) / 2.0
        } else if (ia2..=ib1).contains(&(i as i64)) {
            1.0
        } else {
            0.0
        };
        x[i] *= gain;
        if i > 0 && i < half {
            x[NFFT - i] *= gain;
        }
    }
    planner.plan_fft_inverse(NFFT).process(&mut x);
    for (w, c) in wave.iter_mut().zip(&x) {
        *w = c.re / NFFT as f64;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: ftx_fox_normalize]
    #[test]
    fn normalize_scales_the_peak_to_one_and_leaves_silence() {
        let mut w = [0.5, -2.0, 0.0];
        normalize(&mut w);
        assert_eq!(w, [0.25, -1.0, 0.0]);
        let mut silent = [0.0; 3];
        normalize(&mut silent);
        assert_eq!(silent, [0.0; 3]);
    }
}
