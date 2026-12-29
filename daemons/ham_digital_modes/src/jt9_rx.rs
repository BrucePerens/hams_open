// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT9 receiver: finds 85-symbol frames in audio and decodes them (docs/references/JT9_SPEC.md sections 4 to 6). Sync search over time and
//! frequency on the 16 sync-tone symbols, nine-tone energies per symbol turned into soft bits, then the sequential decoder in `fano`.
//! Own implementation; WSJT-X is a test oracle only.

use crate::fano::fano_decode;
use crate::jt65::unpack_message;
use crate::jt9::SYNC_POSITIONS;
use crate::jt_code::deinterleave_llr;
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use std::f64::consts::TAU;

/// One decoded JT9 transmission.
// [@ANCHOR: jt9_decoded]
#[derive(Debug, Clone)]
pub struct Jt9Decoded {
    /// The message text.
    pub text: String,
    /// Frequency of the sync tone (tone 0) in Hz.
    pub frequency_hz: f64,
    /// Start of the first symbol, seconds from the start of the audio.
    pub start_s: f64,
    /// Sync strength: mean sync-tone energy over mean energy at the same frequency during data symbols.
    pub sync_ratio: f64,
    /// Cycles the sequential decoder needed.
    pub cycles: usize,
}

fn is_sync(j: usize) -> bool {
    SYNC_POSITIONS.contains(&(j + 1))
}

/// Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential.
// [@ANCHOR: ham_digital_modes:jt9_tone_energy]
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

/// Candidate frames: (sync strength, first-symbol sample, sync tone Hz), strongest first, one per 3 Hz.
// [@ANCHOR: ham_digital_modes:jt9_find_candidates]
fn find_candidates(
    x: &[f32],
    fs: f64,
    nsps: usize,
    f_lo: f64,
    f_hi: f64,
    t_max: f64,
) -> Vec<(f64, f64, f64)> {
    let step = nsps as f64 / 4.0;
    let nfft = 32768usize;
    let df = fs / nfft as f64;
    let b_lo = (f_lo / df).floor() as usize;
    let b_hi = ((f_hi / df).ceil() as usize).min(nfft / 2 - 1);
    if b_hi <= b_lo {
        return Vec::new();
    }
    let nb = b_hi - b_lo + 1;
    let mut starts = Vec::new();
    while ((starts.len() as f64 * step) as usize) + nsps <= x.len() {
        starts.push((starts.len() as f64 * step) as usize);
    }
    let need = 4 * 84 + 1;
    if starts.len() < need {
        return Vec::new();
    }
    let q_first_max = ((t_max * fs / step) as usize).min(starts.len() - need);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let mut energy = vec![0f32; starts.len() * nb];
    let mut buf = vec![Complex32::new(0.0, 0.0); nfft];
    for (qi, &s) in starts.iter().enumerate() {
        for (i, c) in buf.iter_mut().enumerate() {
            *c = Complex32::new(if i < nsps { x[s + i] } else { 0.0 }, 0.0);
        }
        fft.process(&mut buf);
        for b in 0..nb {
            energy[qi * nb + b] = buf[b_lo + b].norm_sqr();
        }
    }
    let mut peaks: Vec<(f64, usize, usize)> = Vec::new();
    for q0 in 0..=q_first_max {
        for b in 0..nb {
            let (mut s1, mut s0) = (0f64, 0f64);
            for j in 0..85 {
                let e = f64::from(energy[(q0 + 4 * j) * nb + b]);
                if is_sync(j) {
                    s1 += e;
                } else {
                    s0 += e;
                }
            }
            let r = (s1 / 16.0) / (s0 / 69.0).max(1e-30);
            if r > 1.5 {
                peaks.push((r, q0, b));
            }
        }
    }
    peaks.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let mut chosen: Vec<(f64, f64, f64)> = Vec::new();
    for (r, q0, b) in peaks {
        let f = (b_lo + b) as f64 * df;
        if chosen.iter().any(|c| (c.2 - f).abs() < 3.0) {
            continue;
        }
        chosen.push((r, q0 as f64 * step, f));
        if chosen.len() >= 8 {
            break;
        }
    }
    chosen
}

/// Soft bits from the eight data-tone energies of one symbol (tone t = Gray code of the value + 1): log odds for the three bits of the
/// value, most significant first.
// [@ANCHOR: ham_digital_modes:jt9_soft_bits]
fn soft_bits(energies: &[f64; 8], beta: f64) -> [f32; 3] {
    // energies normalised to unit noise mean; log-sum-exp of beta * E over the tones whose value has the bit set or clear
    let mut sum = [[0f64; 2]; 3];
    for v in 0..8usize {
        let g = v ^ (v >> 1);
        let w = (beta * energies[g]).exp();
        for (j, s) in sum.iter_mut().enumerate() {
            s[(v >> (2 - j)) & 1] += w;
        }
    }
    [0, 1, 2].map(|j| (sum[j][1].max(1e-300).ln() - sum[j][0].max(1e-300).ln()) as f32)
}

/// Decode every JT9 transmission found in `samples` (sample rate `fs`, `nsps` samples per symbol, 6912 for the one minute mode) whose
/// sync tone lies between `f_lo` and `f_hi` Hz and whose first symbol starts within `t_max` seconds of the start.
// [@ANCHOR: jt9_decode_audio]
pub fn decode_audio(
    samples: &[f32],
    fs: f64,
    nsps: usize,
    f_lo: f64,
    f_hi: f64,
    t_max: f64,
) -> Vec<Jt9Decoded> {
    let baud = fs / nsps as f64;
    let mut found: Vec<Jt9Decoded> = Vec::new();
    for (ratio, t_coarse, f_coarse) in find_candidates(samples, fs, nsps, f_lo, f_hi, t_max) {
        let sync_places: Vec<usize> = (0..85).filter(|&j| is_sync(j)).collect();
        let data_places: Vec<usize> = (0..85).filter(|&j| !is_sync(j)).collect();
        let mut best = (-1.0f64, t_coarse, f_coarse);
        for ti in -4..=4 {
            let t0 = t_coarse + ti as f64 * nsps as f64 / 16.0;
            if t0 < 0.0 {
                continue;
            }
            for fi in -5..=5 {
                let f0 = f_coarse + fi as f64 * 0.15;
                let mut sum = 0.0;
                let mut ok = true;
                for &j in &sync_places {
                    let s = (t0 + j as f64 * nsps as f64).round() as usize;
                    if s + nsps > samples.len() {
                        ok = false;
                        break;
                    }
                    sum += tone_energy(samples, s, nsps, f0, fs);
                }
                if ok && sum > best.0 {
                    best = (sum, t0, f0);
                }
            }
        }
        if best.0 < 0.0 {
            continue;
        }
        let (_, t0, f0) = best;
        // energies of tones 1..8 for the 69 data symbols
        let mut e = vec![[0f64; 8]; 69];
        let mut complete = true;
        'outer: for (k, &j) in data_places.iter().enumerate() {
            let s = (t0 + j as f64 * nsps as f64).round() as usize;
            if s + nsps > samples.len() {
                complete = false;
                break 'outer;
            }
            for (t, energy) in e[k].iter_mut().enumerate() {
                *energy = tone_energy(samples, s, nsps, f0 + (t + 1) as f64 * baud, fs);
            }
        }
        if !complete {
            continue;
        }
        // noise: the mean energy of the seven weakest tones of each symbol, with a correction for dropping the strongest
        let mut noise = 0.0;
        for sym in &e {
            let mut v = *sym;
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            noise += v[..7].iter().sum::<f64>() / 7.0;
        }
        noise = (noise / 69.0).max(1e-30) * 1.3;
        for beta in [0.5f64, 1.0, 0.25] {
            let mut tx = [0f32; 206];
            for (k, sym) in e.iter().enumerate() {
                let norm: [f64; 8] = std::array::from_fn(|t| sym[t] / noise);
                let bits = soft_bits(&norm, beta);
                for (j, &b) in bits.iter().enumerate() {
                    let idx = 3 * k + j;
                    if idx < 206 {
                        tx[idx] = b;
                    }
                }
            }
            let llr = deinterleave_llr(&tx);
            if let Some((m, cycles)) = fano_decode(&llr, 1.0, 100_000) {
                if let Some(text) = unpack_message(&m) {
                    if !found.iter().any(|d| d.text == text) {
                        found.push(Jt9Decoded {
                            text,
                            frequency_hz: f0,
                            start_s: t0 / fs,
                            sync_ratio: ratio,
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
