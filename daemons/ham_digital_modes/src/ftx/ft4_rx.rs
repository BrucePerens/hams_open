// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT4 receive: sync search over the four 4-symbol sync words, per-symbol soft metrics, shared
//! LDPC decoder (docs/references/FT4_SPEC.md).

use super::ft4::{scramble, NN, NSPS, SAMPLE_RATE};
use super::ldpc::bp_decode;
use super::message::unpack77;

const FS: f64 = SAMPLE_RATE as f64;
/// Tone spacing, equal to the baud rate.
const DF: f64 = FS / NSPS as f64;
/// Spectrogram bin spacing: a quarter of the tone spacing.
const BIN: f64 = DF / 4.0;
/// Spectrogram hop: a quarter symbol.
const HOP: usize = NSPS / 4;
const SYNC: [[usize; 4]; 4] = [[0, 1, 3, 2], [1, 0, 2, 3], [2, 3, 1, 0], [3, 2, 0, 1]];
const SYNC_AT: [usize; 4] = [0, 33, 66, 99];
const GRAY: [u8; 4] = [0, 1, 3, 2];
const MAX_CANDIDATES: usize = 40;
/// Nominal start of the first symbol in a slot, seconds.
const T_START: f64 = 0.5;

/// One decoded FT4 message.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub text: String,
    /// Frequency of tone 0, Hz.
    pub freq: f64,
    /// Start of the first symbol relative to the nominal 0.5 s, seconds.
    pub dt: f64,
    /// Sync quality: fraction of sync-symbol power on the expected tones (0.25 is noise).
    pub sync: f32,
}

/// Complex amplitude of tone frequency `f` over the 576 samples starting at `start`.
// [@ANCHOR: ftx_ft4_rx_tone_amp]
fn tone_amp(x: &[f32], start: i64, f: f64) -> (f64, f64) {
    let w = 2.0 * std::f64::consts::PI * f / FS;
    let (rs, rc) = w.sin_cos();
    let (mut cr, mut ci) = (1.0f64, 0.0f64);
    let (mut re, mut im) = (0.0, 0.0);
    for n in 0..NSPS {
        let i = start + n as i64;
        if i >= 0 && (i as usize) < x.len() {
            let v = x[i as usize] as f64;
            re += v * cr;
            im -= v * ci;
        }
        let (nr, ni) = (cr * rc - ci * rs, cr * rs + ci * rc);
        cr = nr;
        ci = ni;
    }
    (re, im)
}

/// Power spectrogram: `p[bin][frame]` is the power of frequency `f_lo + bin*BIN` over the 576
/// samples starting at `frame*HOP`.
// [@ANCHOR: ftx_ft4_rx_spectrogram]
fn spectrogram(x: &[f32], f_lo: f64, nbins: usize) -> Vec<Vec<f32>> {
    let nframes = x.len().saturating_sub(NSPS) / HOP + 1;
    let mut out = Vec::with_capacity(nbins);
    let mut cum = vec![(0.0f64, 0.0f64); x.len() + 1];
    for b in 0..nbins {
        let w = 2.0 * std::f64::consts::PI * (f_lo + b as f64 * BIN) / FS;
        let (rs, rc) = w.sin_cos();
        let (mut cr, mut ci) = (1.0f64, 0.0f64);
        let (mut ar, mut ai) = (0.0f64, 0.0f64);
        for (n, &v) in x.iter().enumerate() {
            // x[n] * e^{-i w n}
            ar += v as f64 * cr;
            ai -= v as f64 * ci;
            cum[n + 1] = (ar, ai);
            let (nr, ni) = (cr * rc - ci * rs, cr * rs + ci * rc);
            cr = nr;
            ci = ni;
            if n & 1023 == 1023 {
                let m = (cr * cr + ci * ci).sqrt();
                cr /= m;
                ci /= m;
            }
        }
        let row: Vec<f32> = (0..nframes)
            .map(|t| {
                let (a, b2) = (cum[t * HOP + NSPS], cum[t * HOP]);
                let (dr, di) = (a.0 - b2.0, a.1 - b2.1);
                (dr * dr + di * di) as f32
            })
            .collect();
        out.push(row);
    }
    out
}

/// Sync score of a candidate on the spectrogram: sync-tone power over all-tone power.
// [@ANCHOR: ftx_ft4_rx_grid_sync]
fn grid_sync(p: &[Vec<f32>], t: usize, b: usize) -> f32 {
    let (mut s, mut all) = (0.0f32, 0.0f32);
    for (w, &k0) in SYNC_AT.iter().enumerate() {
        for i in 0..4 {
            let fr = t + 4 * (k0 + i);
            for m in 0..4 {
                let v = p[b + 4 * m][fr];
                all += v;
                if m == SYNC[w][i] {
                    s += v;
                }
            }
        }
    }
    if all > 0.0 {
        s / all
    } else {
        0.0
    }
}

/// The 4 tone amplitudes of each of the 103 symbols for a candidate start (samples) and tone-0
/// frequency.
// [@ANCHOR: ftx_ft4_rx_amps]
fn amps(x: &[f32], start: i64, f0: f64) -> Vec<[f64; 4]> {
    (0..NN)
        .map(|k| {
            let mut a = [0.0; 4];
            for (m, am) in a.iter_mut().enumerate() {
                let (re, im) = tone_amp(x, start + (k * NSPS) as i64, f0 + m as f64 * DF);
                *am = (re * re + im * im).sqrt();
            }
            a
        })
        .collect()
}

/// Sync score from exact amplitudes of the 16 sync symbols only.
// [@ANCHOR: ftx_ft4_rx_amp_sync]
fn amp_sync(x: &[f32], start: i64, f0: f64) -> f64 {
    let (mut s, mut all) = (0.0, 0.0);
    for (w, &k0) in SYNC_AT.iter().enumerate() {
        for i in 0..4 {
            for m in 0..4 {
                let (re, im) = tone_amp(x, start + ((k0 + i) * NSPS) as i64, f0 + m as f64 * DF);
                let v = re * re + im * im;
                all += v;
                if m == SYNC[w][i] {
                    s += v;
                }
            }
        }
    }
    if all > 0.0 {
        s / all
    } else {
        0.0
    }
}

/// 174 log-likelihood ratios (positive = bit 1) from tone amplitudes: for each of the two bits of a
/// data symbol, the strongest tone consistent with 1 minus the strongest consistent with 0.
// [@ANCHOR: ftx_ft4_rx_llr]
fn llr(a: &[[f64; 4]], scale: f64) -> [f32; 174] {
    let mut raw = [0.0f64; 174];
    let mut j = 0;
    for k in (0..NN).filter(|k| !SYNC_AT.iter().any(|&s| (s..s + 4).contains(k))) {
        for bit in 0..2 {
            let (mut m1, mut m0) = (0.0f64, 0.0f64);
            for (tone, &amp) in a[k].iter().enumerate() {
                let v = GRAY.iter().position(|&g| g as usize == tone).unwrap();
                let set = (v >> (1 - bit)) & 1 == 1;
                if set {
                    m1 = m1.max(amp);
                } else {
                    m0 = m0.max(amp);
                }
            }
            raw[j] = m1 - m0;
            j += 1;
        }
    }
    let mean = raw.iter().map(|v| v * v).sum::<f64>() / 174.0;
    let sd = mean.sqrt().max(1e-12);
    let mut o = [0.0f32; 174];
    for (d, r) in o.iter_mut().zip(raw.iter()) {
        *d = (r / sd * scale) as f32;
    }
    o
}

/// Decode one candidate to message text.
// [@ANCHOR: ftx_ft4_rx_try_decode]
fn try_decode(a: &[[f64; 4]]) -> Option<String> {
    for scale in [1.5, 2.5, 4.0] {
        if let Some(bits) = bp_decode(&llr(a, scale), 40) {
            if let Some(t) = unpack77(&scramble(&bits)) {
                return Some(t);
            }
        }
    }
    None
}

/// Decode every FT4 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz.
// [@ANCHOR: ftx_ft4_decode]
pub fn decode(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<Decoded> {
    if x.len() < (NN + 1) * NSPS {
        return vec![];
    }
    // A reversed or non-finite range finds nothing (it used to underflow `nbins - 12` and panic).
    if !(f_lo.is_finite() && f_hi.is_finite() && f_hi >= f_lo) {
        return vec![];
    }
    let f_hi = f_hi.min(FS / 2.0);
    let span = 3.0 * DF;
    let nbins = ((f_hi - f_lo + span) / BIN).ceil() as usize + 1;
    let p = spectrogram(x, f_lo, nbins);
    let nframes = p[0].len();
    let need = 4 * (NN - 1) + 4;
    if nframes <= need {
        return vec![];
    }
    // Candidate grid: every (frame, bin) whose whole signal fits.
    let nb0 = ((f_hi - f_lo) / BIN).floor() as usize + 1;
    let mut cands: Vec<(f32, usize, usize)> = vec![];
    for b in 0..nb0.min(nbins - 12) {
        for t in 0..nframes - need {
            let s = grid_sync(&p, t, b);
            if s > 0.33 {
                cands.push((s, t, b));
            }
        }
    }
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Keep the strongest candidates that are not near an already kept one.
    let mut kept: Vec<(f32, usize, usize)> = vec![];
    for c in cands {
        if kept
            .iter()
            .all(|k| (k.1 as i64 - c.1 as i64).abs() > 4 || (k.2 as i64 - c.2 as i64).abs() > 6)
        {
            kept.push(c);
            if kept.len() >= MAX_CANDIDATES {
                break;
            }
        }
    }
    let mut out: Vec<Decoded> = vec![];
    for (_, t, b) in kept {
        let (t0, f0) = ((t * HOP) as i64, f_lo + b as f64 * BIN);
        // Refine time (+-72 samples) and frequency (+-2.6 Hz) on the exact sync score.
        let mut best = (-1.0f64, t0, f0);
        for dt in (-72..=72).step_by(24) {
            for df in [-2.6, -1.3, 0.0, 1.3, 2.6] {
                let s = amp_sync(x, t0 + dt, f0 + df);
                if s > best.0 {
                    best = (s, t0 + dt, f0 + df);
                }
            }
        }
        let a = amps(x, best.1, best.2);
        if let Some(text) = try_decode(&a) {
            if !out.iter().any(|d| d.text == text) {
                out.push(Decoded {
                    text,
                    freq: best.2,
                    dt: best.1 as f64 / FS - T_START,
                    sync: best.0 as f32,
                });
            }
        }
    }
    out
}
