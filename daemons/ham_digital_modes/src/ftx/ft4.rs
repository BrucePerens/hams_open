// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT4 transmit side: tones and GFSK audio (docs/references/FT4_SPEC.md).

use super::ldpc::encode174;
use super::message::pack77;

/// Samples per symbol at 12 kHz (20.833 baud).
pub const NSPS: usize = 576;
/// Channel symbols per transmission: 16 sync + 87 data.
pub const NN: usize = 103;
/// Sample rate of all FT4 audio here.
pub const SAMPLE_RATE: u32 = 12_000;

/// The fixed sequence XORed onto the 77 message bits before CRC and LDPC encoding.
const SCRAMBLE: [u8; 77] = [
    0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 0,
    1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1,
    1, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0, 1,
];
/// The four 4-symbol sync words, at symbols 0-3, 33-36, 66-69 and 99-102.
const SYNC: [[u8; 4]; 4] = [[0, 1, 3, 2], [1, 0, 2, 3], [2, 3, 1, 0], [3, 2, 0, 1]];
const GRAY: [u8; 4] = [0, 1, 3, 2];

/// XOR the scrambling sequence onto message bits (its own inverse).
// [@ANCHOR: ftx_ft4_scramble]
pub fn scramble(bits: &[u8; 77]) -> [u8; 77] {
    let mut o = *bits;
    for (b, s) in o.iter_mut().zip(SCRAMBLE.iter()) {
        *b ^= s;
    }
    o
}

/// The 103 FT4 channel tones for 77 message bits.
// [@ANCHOR: ftx_ft4_tones_from_bits]
pub fn tones_from_bits(msg: &[u8; 77]) -> [u8; NN] {
    let cw = encode174(&scramble(msg));
    let mut data = [0u8; 87];
    for (i, d) in data.iter_mut().enumerate() {
        *d = GRAY[(2 * cw[2 * i] + cw[2 * i + 1]) as usize];
    }
    let mut t = [0u8; NN];
    t[0..4].copy_from_slice(&SYNC[0]);
    t[4..33].copy_from_slice(&data[0..29]);
    t[33..37].copy_from_slice(&SYNC[1]);
    t[37..66].copy_from_slice(&data[29..58]);
    t[66..70].copy_from_slice(&SYNC[2]);
    t[70..99].copy_from_slice(&data[58..87]);
    t[99..103].copy_from_slice(&SYNC[3]);
    t
}

/// The 103 FT4 channel tones for message text, or `None` if it cannot be packed.
// [@ANCHOR: ftx_ft4_tones]
pub fn tones(text: &str) -> Option<[u8; NN]> {
    Some(tones_from_bits(&pack77(text)?))
}

// [@ANCHOR: ftx_ft4_pulse]
fn pulse(t: f64) -> f64 {
    // Gaussian frequency pulse, BT = 1, t in symbol periods.
    let c = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt();
    0.5 * (libm::erf(c * (t + 0.5)) - libm::erf(c * (t - 0.5)))
}

/// Continuous-phase Gaussian FSK audio for 103 tones: tone `k` at `f0 + 20.833 k` Hz, unit
/// amplitude, 105 symbol times long (one silent-deviation slot before and after the tones, with a
/// raised-cosine ramp over each).
// [@ANCHOR: ftx_ft4_modulate]
pub fn modulate(tones: &[u8; NN], f0: f64) -> Vec<f32> {
    modulate_at(tones, f0, SAMPLE_RATE)
}

/// `modulate` at another sample rate, a whole multiple of 12 kHz (the relay's sound card runs at 48 kHz).
// [@ANCHOR: ftx_ft4_modulate_at]
pub fn modulate_at(tones: &[u8; NN], f0: f64, rate: u32) -> Vec<f32> {
    // Any other rate would give a wrong symbol length (not a whole multiple) or none at all (below 12 kHz).
    if rate == 0 || !rate.is_multiple_of(SAMPLE_RATE) {
        return Vec::new();
    }
    let nsps = NSPS * (rate / SAMPLE_RATE) as usize;
    let dw = 2.0 * std::f64::consts::PI * f0 / rate as f64;
    let mut out: Vec<f32> = phases(tones, nsps, dw)
        .into_iter()
        .map(|p| p.sin() as f32)
        .collect();
    ramp(&mut out, nsps);
    out
}

/// The FT4 signal at 12 kHz as complex baseband (tone 0 at 0 Hz, unit amplitude), starting one
/// symbol time before symbol 0 (see `modulate`). Used to subtract a decoded signal from a slot.
// [@ANCHOR: ftx_ft4_baseband]
pub(crate) fn baseband(tones: &[u8; NN]) -> Vec<(f32, f32)> {
    let ph = phases(tones, NSPS, 0.0);
    let mut re: Vec<f32> = ph.iter().map(|p| p.cos() as f32).collect();
    let mut im: Vec<f32> = ph.iter().map(|p| p.sin() as f32).collect();
    ramp(&mut re, NSPS);
    ramp(&mut im, NSPS);
    re.into_iter().zip(im).collect()
}

/// Phase at each sample of the FT4 signal: carrier step `dw` per sample plus the Gaussian-smoothed tone deviation.
// [@ANCHOR: ftx_ft4_phases]
fn phases(tones: &[u8; NN], nsps: usize, dw: f64) -> Vec<f64> {
    let n = (NN + 2) * nsps;
    let step = 2.0 * std::f64::consts::PI / nsps as f64;
    let tone_at = |slot: i64| -> f64 {
        if (1..=NN as i64).contains(&slot) {
            tones[(slot - 1) as usize] as f64
        } else {
            0.0
        }
    };
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f64;
    for s in 0..n {
        out.push(phase);
        let q = (s / nsps) as i64;
        let mut dev = 0.0;
        for j in q - 1..=q + 1 {
            let t = ((s + 1) as f64 - (j as f64 + 0.5) * nsps as f64) / nsps as f64;
            dev += tone_at(j) * pulse(t);
        }
        phase += dw + step * dev;
        if phase > 2.0 * std::f64::consts::PI {
            phase -= 2.0 * std::f64::consts::PI;
        }
    }
    out
}

/// Raised-cosine ramp over the first and last symbol time.
// [@ANCHOR: ftx_ft4_ramp]
fn ramp(out: &mut [f32], nsps: usize) {
    let n = out.len();
    for i in 0..nsps {
        let w = (0.5 * (1.0 - (std::f64::consts::PI * i as f64 / nsps as f64).cos())) as f32;
        out[i] *= w;
        out[n - 1 - i] *= w;
    }
}

/// Audio (12 kHz mono) for message text with tone 0 at `f0` Hz.
// [@ANCHOR: ftx_ft4_synthesize]
pub fn synthesize(text: &str, f0: f64) -> Option<Vec<f32>> {
    Some(modulate(&tones(text)?, f0))
}

/// Audio at `rate` (a whole multiple of 12 kHz) for message text with tone 0 at `f0` Hz.
// [@ANCHOR: ftx_ft4_synthesize_at]
pub fn synthesize_at(text: &str, f0: f64, rate: u32) -> Option<Vec<f32>> {
    if rate == 0 || !rate.is_multiple_of(SAMPLE_RATE) {
        return None;
    }
    Some(modulate_at(&tones(text)?, f0, rate))
}
