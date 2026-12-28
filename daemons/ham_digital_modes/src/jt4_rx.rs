// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT4 receiver: finds 206-symbol frames in audio and decodes them (docs/references/JT4_SPEC.md sections 2 to 4). Sync search over time and
//! frequency on the sync bit carried in the low bit of every tone, soft bits from the two tones each data bit chooses between, then the
//! sequential decoder in `fano`. Own implementation; WSJT-X is a test oracle only.

use crate::fano::fano_decode;
use crate::jt4::{BAUD, SYNC};
use crate::jt65::unpack_message;
use crate::jt_code::deinterleave_llr;
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use std::f64::consts::TAU;

/// One decoded JT4 transmission.
// [@ANCHOR: jt4_decoded]
#[derive(Debug, Clone)]
pub struct Jt4Decoded {
    /// The message text.
    pub text: String,
    /// Frequency of tone 0 in Hz.
    pub frequency_hz: f64,
    /// Start of the first symbol, seconds from the start of the audio.
    pub start_s: f64,
    /// True when the sync bits were inverted.
    pub inverted_sync: bool,
    /// Cycles the sequential decoder needed.
    pub cycles: usize,
}

/// Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential.
// [@ANCHOR: ham_digital_modes:jt4_tone_energy]
fn tone_energy(x: &[f32], start: usize, len: usize, f: f64, fs: f64) -> f64 {
    let w = TAU * f / fs;
    let (sn, cs) = w.sin_cos();
    let (mut re, mut im) = (1.0f64, 0.0f64);
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for &v in &x[start..start + len] {
        let v = f64::from(v);
        a += v * re;
        b += v * im;
        let nre = re * cs + im * sn;
        im = im * cs - re * sn;
        re = nre;
    }
    a * a + b * b
}

/// The four tone energies of symbol `i` for a frame starting at sample `t0` with tone 0 at `f0`.
// [@ANCHOR: ham_digital_modes:jt4_symbol_energies]
fn symbol_energies(
    x: &[f32],
    fs: f64,
    sps: f64,
    t0: f64,
    f0: f64,
    step_hz: f64,
    i: usize,
) -> Option<[f64; 4]> {
    let s = (t0 + i as f64 * sps).round() as usize;
    let len = sps as usize;
    if s + len > x.len() {
        return None;
    }
    Some(std::array::from_fn(|k| {
        tone_energy(x, s, len, f0 + k as f64 * step_hz, fs)
    }))
}

/// How well the sync bits fit: the energy in the tones whose low bit matches the sync vector minus the energy in the others, over the
/// total; positive for the normal sync, negative for the inverted one.
// [@ANCHOR: ham_digital_modes:jt4_sync_score]
fn sync_score(e: &[f64; 4], i: usize) -> f64 {
    let s = SYNC[i + 1] as usize;
    let matching = e[s] + e[2 + s];
    let other = e[1 - s] + e[3 - s];
    (matching - other) / (matching + other).max(1e-30)
}

/// Candidate frames: (|sync score|, first-symbol sample, tone 0 Hz), strongest first, one per 8 Hz.
// [@ANCHOR: ham_digital_modes:jt4_find_candidates]
fn find_candidates(
    x: &[f32],
    fs: f64,
    m: f64,
    f_lo: f64,
    f_hi: f64,
    t_max: f64,
) -> Vec<(f64, f64, f64)> {
    let sps = fs / BAUD;
    let win = sps as usize;
    let step = sps / 4.0;
    let nfft = 8192usize;
    let df = fs / nfft as f64;
    let spacing_bins = (BAUD * m / df).round() as usize;
    let b_lo = (f_lo / df).floor() as usize;
    let b_hi = ((f_hi / df).ceil() as usize).min(nfft / 2 - 1 - 3 * spacing_bins);
    if b_hi <= b_lo {
        return Vec::new();
    }
    let nb = b_hi - b_lo + 1 + 3 * spacing_bins;
    let mut starts = Vec::new();
    while ((starts.len() as f64 * step) as usize) + win <= x.len() {
        starts.push((starts.len() as f64 * step) as usize);
    }
    let need = 4 * 205 + 1;
    if starts.len() < need {
        return Vec::new();
    }
    let q_first_max = ((t_max * fs / step) as usize).min(starts.len() - need);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let mut energy = vec![0f32; starts.len() * nb];
    let mut buf = vec![Complex32::new(0.0, 0.0); nfft];
    for (qi, &s) in starts.iter().enumerate() {
        for (i, c) in buf.iter_mut().enumerate() {
            *c = Complex32::new(if i < win { x[s + i] } else { 0.0 }, 0.0);
        }
        fft.process(&mut buf);
        for b in 0..nb {
            energy[qi * nb + b] = buf[b_lo + b].norm_sqr();
        }
    }
    let mut peaks: Vec<(f64, usize, usize)> = Vec::new();
    for q0 in 0..=q_first_max {
        for b in 0..=(b_hi - b_lo) {
            let mut total = 0.0;
            for i in 0..206 {
                let row = (q0 + 4 * i) * nb;
                let e: [f64; 4] =
                    std::array::from_fn(|k| f64::from(energy[row + b + k * spacing_bins]));
                total += sync_score(&e, i);
            }
            let r = (total / 206.0).abs();
            if r > 0.05 {
                peaks.push((r, q0, b));
            }
        }
    }
    peaks.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let mut chosen: Vec<(f64, f64, f64)> = Vec::new();
    for (r, q0, b) in peaks {
        let f = (b_lo + b) as f64 * df;
        if chosen.iter().any(|c| (c.2 - f).abs() < 8.0) {
            continue;
        }
        chosen.push((r, q0 as f64 * step, f));
        if chosen.len() >= 6 {
            break;
        }
    }
    chosen
}

/// Decode every JT4 transmission found in `samples` (sample rate `fs`, sub-mode tone spacing multiplier `m`: 1, 2, 4, 9, 18, 36 or 72
/// for A to G) whose tone 0 lies between `f_lo` and `f_hi` Hz and whose first symbol starts within `t_max` seconds of the start.
// [@ANCHOR: jt4_decode_audio]
pub fn decode_audio(
    samples: &[f32],
    fs: f64,
    m: f64,
    f_lo: f64,
    f_hi: f64,
    t_max: f64,
) -> Vec<Jt4Decoded> {
    let sps = fs / BAUD;
    let step_hz = BAUD * m;
    let mut found: Vec<Jt4Decoded> = Vec::new();
    for (_, t_coarse, f_coarse) in find_candidates(samples, fs, m, f_lo, f_hi, t_max) {
        let mut best = (f64::MIN, t_coarse, f_coarse);
        for ti in -2..=2 {
            let t0 = t_coarse + ti as f64 * sps / 8.0;
            if t0 < 0.0 {
                continue;
            }
            for fi in -3..=3 {
                let f0 = f_coarse + fi as f64 * 0.4;
                let mut total = 0.0;
                let mut ok = true;
                for i in (0..206).step_by(2) {
                    match symbol_energies(samples, fs, sps, t0, f0, step_hz, i) {
                        Some(e) => total += sync_score(&e, i),
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok && total.abs() > best.0 {
                    best = (total.abs(), t0, f0);
                }
            }
        }
        if best.0 == f64::MIN {
            continue;
        }
        let (_, t0, f0) = best;
        let mut e = Vec::with_capacity(206);
        for i in 0..206 {
            match symbol_energies(samples, fs, sps, t0, f0, step_hz, i) {
                Some(v) => e.push(v),
                None => break,
            }
        }
        if e.len() < 206 {
            continue;
        }
        let total: f64 = e.iter().enumerate().map(|(i, v)| sync_score(v, i)).sum();
        let inverted = total < 0.0;
        // A strong neighbour's leakage makes a candidate whose bits are nearly all one value, which decodes to the all-zero code word; real
        // bits, wanted or noise, are balanced.
        let ones = e
            .iter()
            .enumerate()
            .filter(|(i, v)| {
                let s = (SYNC[i + 1] as usize) ^ usize::from(inverted);
                v[2 + s] > v[s]
            })
            .count();
        if !(52..=154).contains(&ones) {
            continue;
        }
        for beta in [0.5f64, 1.0, 0.25] {
            // noise from the two tones that do not carry the symbol
            let mut noise = 0.0;
            for (i, v) in e.iter().enumerate() {
                let s = (SYNC[i + 1] as usize) ^ usize::from(inverted);
                noise += (v[1 - s] + v[3 - s]) / 2.0;
            }
            noise = (noise / 206.0).max(1e-30);
            let mut tx = [0f32; 206];
            for (i, v) in e.iter().enumerate() {
                let s = (SYNC[i + 1] as usize) ^ usize::from(inverted);
                tx[i] = (beta * (v[2 + s] - v[s]) / noise) as f32;
            }
            let llr = deinterleave_llr(&tx);
            if let Some((msg, cycles)) = fano_decode(&llr, 1.0, 100_000) {
                if let Some(text) = unpack_message(&msg) {
                    if !found.iter().any(|d| d.text == text) {
                        found.push(Jt4Decoded {
                            text,
                            frequency_hz: f0,
                            start_s: t0 / fs,
                            inverted_sync: inverted,
                            cycles,
                        });
                    }
                }
                break;
            }
        }
    }
    found
}
