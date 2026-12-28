// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 receiver: finds frames in a buffer of 12 kHz audio, sync word first, then matched filter
//! and belief propagation (docs/references/MSK144_SPEC.md, "Receive"). Receive only.

use super::ldpc::{bp_decode, N};
use super::{FRAME_SAMPLES, SAMPLE_RATE, SYNC_WORD};
use crate::ftx::unpack77;

/// Samples between the start of the first and the start of the second sync word.
const SYNC_GAP: usize = 56 * 6;
/// Length of the sync-word waveform, in samples.
const SYNC_LEN: usize = 42;
const FIR_TAPS: usize = 31;
/// Most sync words that may be wrong (of 16) for a frame to be tried; most hard errors accepted.
const MAX_BAD_SYNC: usize = 4;
const MAX_HARD_ERRORS: usize = 18;
const BP_ITERATIONS: usize = 15;
/// Strongest sync peaks tried per call (the CRC rejects the false ones).
const MAX_PEAKS: usize = 40;
/// Sync peaks closer than this many samples count as one.
const PEAK_SEPARATION: usize = 12;
/// Half-width in Hz of the fine frequency search around each trial frequency (they are 25 Hz apart).
const FREQ_SPAN: f64 = 15.0;

/// One decoded frame.
// [@ANCHOR: msk144_decoded_struct]
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    /// The 77 message bits and their text (`None` if the bits are not a valid message).
    pub bits: [u8; 77],
    pub text: Option<String>,
    /// Sample index of the start of the frame in the buffer, and its measured centre frequency.
    pub start: usize,
    pub freq_hz: f32,
}

// [@ANCHOR: ham_digital_modes:msk144_pulse]
fn pulse() -> [f32; 12] {
    let mut p = [0f32; 12];
    for (i, v) in p.iter_mut().enumerate() {
        *v = (i as f32 * std::f32::consts::PI / 12.0).sin();
    }
    p
}

/// The 42-sample complex waveform of a sync word: even-numbered bits on the real arm, odd on the
/// imaginary arm, half a pulse late (the first imaginary half pulse is only its second half).
// [@ANCHOR: ham_digital_modes:msk144_sync_template]
fn sync_template() -> [(f32, f32); SYNC_LEN] {
    let p = pulse();
    let s: Vec<f32> = SYNC_WORD.iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
    let mut re = [0f32; SYNC_LEN];
    let mut im = [0f32; SYNC_LEN];
    for i in 0..6 {
        im[i] = p[6 + i] * s[0];
        re[36 + i] = p[i] * s[7];
    }
    for k in 0..3 {
        for i in 0..12 {
            im[6 + 12 * k + i] = p[i] * s[2 * k + 2];
            re[12 * k + i] = p[i] * s[2 * k + 1];
        }
    }
    let mut t = [(0f32, 0f32); SYNC_LEN];
    for i in 0..SYNC_LEN {
        t[i] = (re[i], im[i]);
    }
    t
}

/// Mix to baseband at `fc` and low-pass (Hann-windowed sinc, 1 kHz cut-off, zero delay).
// [@ANCHOR: ham_digital_modes:msk144_baseband]
pub(super) fn baseband(x: &[f32], fc: f64) -> Vec<(f32, f32)> {
    let w = std::f64::consts::TAU * fc / SAMPLE_RATE as f64;
    let mixed: Vec<(f32, f32)> = x
        .iter()
        .enumerate()
        .map(|(n, &v)| {
            let a = w * n as f64;
            (v * a.cos() as f32, -v * a.sin() as f32)
        })
        .collect();
    let half = FIR_TAPS / 2;
    let fcut = 1700.0 / SAMPLE_RATE as f64;
    let mut h = [0f32; FIR_TAPS];
    for (k, v) in h.iter_mut().enumerate() {
        let m = k as f64 - half as f64;
        let sinc = if m == 0.0 {
            2.0 * fcut
        } else {
            (std::f64::consts::TAU * fcut * m).sin() / (std::f64::consts::PI * m)
        };
        let win = 0.5 - 0.5 * (std::f64::consts::TAU * k as f64 / (FIR_TAPS - 1) as f64).cos();
        *v = (sinc * win) as f32;
    }
    let mut out = vec![(0f32, 0f32); x.len()];
    for (n, o) in out.iter_mut().enumerate() {
        let mut a = (0f32, 0f32);
        for (k, &hk) in h.iter().enumerate() {
            let idx = n + k;
            if idx >= half && idx - half < mixed.len() {
                let m = mixed[idx - half];
                a.0 += hk * m.0;
                a.1 += hk * m.1;
            }
        }
        *o = a;
    }
    out
}

/// Sum over `t` of `c[at + i] * conj(t[i])`.
// [@ANCHOR: ham_digital_modes:msk144_correlate]
fn correlate(c: &[(f32, f32)], at: usize, t: &[(f32, f32); SYNC_LEN]) -> (f32, f32) {
    let mut a = (0f32, 0f32);
    for i in 0..SYNC_LEN {
        let (x, y) = (c[at + i], t[i]);
        a.0 += x.0 * y.0 + x.1 * y.1;
        a.1 += x.1 * y.0 - x.0 * y.1;
    }
    a
}

fn mag(a: (f32, f32)) -> f32 {
    (a.0 * a.0 + a.1 * a.1).sqrt()
}

/// Matched-filter the 864 derotated samples of a frame into 144 soft bits (positive = 1).
// [@ANCHOR: ham_digital_modes:msk144_soft_bits]
fn soft_bits(c: &[(f32, f32)]) -> [f32; 144] {
    let p = pulse();
    let mut s = [0f32; 144];
    s[0] = (0..6).map(|i| c[i].1 * p[6 + i]).sum::<f32>()
        + (0..6)
            .map(|i| c[FRAME_SAMPLES - 6 + i].1 * p[i])
            .sum::<f32>();
    s[1] = (0..12).map(|i| c[i].0 * p[i]).sum::<f32>();
    for i in 1..72 {
        s[2 * i] = (0..12).map(|k| c[i * 12 - 6 + k].1 * p[k]).sum();
        s[2 * i + 1] = (0..12).map(|k| c[i * 12 + k].0 * p[k]).sum();
    }
    s
}

/// Best frequency error (Hz, within `FREQ_SPAN`) of the baseband `c` for a frame starting at `start`,
/// with the coherence of the two sync words at that error: the offset where they add up most.
// [@ANCHOR: ham_digital_modes:msk144_fine_freq]
fn fine_freq(c: &[(f32, f32)], start: usize, tmpl: &[(f32, f32); SYNC_LEN]) -> (f64, f32) {
    let coherent = |df: f64| {
        let w = std::f64::consts::TAU * df / SAMPLE_RATE as f64;
        let ramp = |at: usize| -> (f32, f32) {
            let mut a = (0f32, 0f32);
            for i in 0..SYNC_LEN {
                let (s, co) = (-(w * (at + i - start) as f64)).sin_cos();
                let x = c[at + i];
                let x = (
                    x.0 * co as f32 - x.1 * s as f32,
                    x.0 * s as f32 + x.1 * co as f32,
                );
                let y = tmpl[i];
                a.0 += x.0 * y.0 + x.1 * y.1;
                a.1 += x.1 * y.0 - x.0 * y.1;
            }
            a
        };
        let (a, b) = (ramp(start), ramp(start + SYNC_GAP));
        mag((a.0 + b.0, a.1 + b.1))
    };
    let mut best = (0.0, -1.0f32);
    let mut k = -FREQ_SPAN;
    while k <= FREQ_SPAN {
        let m = coherent(k);
        if m > best.1 {
            best = (k, m);
        }
        k += 2.5;
    }
    best
}

/// The 144 soft bits (positive = 1) of the frame at sample `start` of `c`, a baseband buffer
/// whose carrier is `df` Hz off; carrier phase comes from the two sync words.
// [@ANCHOR: ham_digital_modes:msk144_frame_soft]
fn frame_soft(
    c: &[(f32, f32)],
    start: usize,
    df: f64,
    tmpl: &[(f32, f32); SYNC_LEN],
) -> [f32; 144] {
    let w = std::f64::consts::TAU * df / SAMPLE_RATE as f64;
    let mut f: Vec<(f32, f32)> = (0..FRAME_SAMPLES)
        .map(|n| {
            let (s, co) = (-(w * n as f64)).sin_cos();
            let x = c[start + n];
            (
                x.0 * co as f32 - x.1 * s as f32,
                x.0 * s as f32 + x.1 * co as f32,
            )
        })
        .collect();
    let a = correlate(&f, 0, tmpl);
    let b = correlate(&f, SYNC_GAP, tmpl);
    let ph = (a.1 + b.1).atan2(a.0 + b.0);
    let (s, co) = (-ph).sin_cos();
    for x in f.iter_mut() {
        *x = (x.0 * co - x.1 * s, x.0 * s + x.1 * co);
    }
    soft_bits(&f)
}

/// Decode 144 soft bits (the sum of one or more frames): check the sync words, scale to unit
/// spread, run belief propagation on the 128 data bits.
// [@ANCHOR: ham_digital_modes:msk144_finish]
fn finish(mut soft: [f32; 144]) -> Option<([u8; 77], usize)> {
    let sync_err = |range: std::ops::Range<usize>| {
        range
            .zip(SYNC_WORD)
            .filter(|&(i, w)| (soft[i] >= 0.0) != (w == 1))
            .count()
    };
    if sync_err(0..8) + sync_err(56..64) > MAX_BAD_SYNC {
        return None;
    }
    let av = soft.iter().sum::<f32>() / 144.0;
    let av2 = soft.iter().map(|v| v * v).sum::<f32>() / 144.0;
    let sd = (av2 - av * av).sqrt();
    if sd <= 0.0 {
        return None;
    }
    for v in soft.iter_mut() {
        *v /= sd;
    }
    let mut llr = [0f32; N];
    llr[..48].copy_from_slice(&soft[8..56]);
    llr[48..].copy_from_slice(&soft[64..]);
    for v in llr.iter_mut() {
        *v *= 2.0 / (0.6 * 0.6);
    }
    let (bits, hard) = bp_decode(&llr, BP_ITERATIONS)?;
    (hard < MAX_HARD_ERRORS).then_some((bits, hard))
}

/// Decode the frame at `start`, and failing that the sum of its soft bits with those of the
/// neighbouring frames (a meteor ping usually spans several repeats of the same message).
// [@ANCHOR: ham_digital_modes:msk144_try_frame]
fn try_frame(
    c: &[(f32, f32)],
    start: usize,
    fc: f64,
    df: f64,
    tmpl: &[(f32, f32); SYNC_LEN],
) -> Option<Decoded> {
    let normalised = |s: usize| {
        let mut v = frame_soft(c, s, df, tmpl);
        let sd = (v.iter().map(|x| x * x).sum::<f32>() / 144.0).sqrt();
        if sd > 0.0 {
            v.iter_mut().for_each(|x| *x /= sd);
        }
        v
    };
    // Frames at start + k * 864 for k in -2..=2 that fit in the buffer.
    let at = |k: i64| -> Option<usize> {
        let s = start as i64 + k * FRAME_SAMPLES as i64;
        (s >= 0 && s as usize + FRAME_SAMPLES <= c.len()).then_some(s as usize)
    };
    let frames: Vec<(i64, [f32; 144])> = (-2..=2)
        .filter_map(|k| at(k).map(|s| (k, normalised(s))))
        .collect();
    // Every run of consecutive frames that includes the one at `start`, shortest first.
    for len in 1..=frames.len() {
        for first in 0..=frames.len() - len {
            let run = &frames[first..first + len];
            if !run.iter().any(|(k, _)| *k == 0) {
                continue;
            }
            let mut sum = [0f32; 144];
            for (_, v) in run {
                for i in 0..144 {
                    sum[i] += v[i];
                }
            }
            if let Some((bits, _)) = finish(sum) {
                return Some(Decoded {
                    bits,
                    text: unpack77(&bits),
                    start,
                    freq_hz: (fc + df) as f32,
                });
            }
        }
    }
    None
}

/// A longer buffer is searched in blocks of `BLOCK` samples (2 s) that start `BLOCK_STEP` apart, so
/// the overlap holds the five frames that are summed around a sync peak.
const BLOCK: usize = 24_000;
const BLOCK_STEP: usize = BLOCK - 6 * FRAME_SAMPLES;

/// Find and decode MSK144 frames in `samples` (12 kHz audio): the sync words are searched within
/// `tol_hz` of `centre_hz` (the middle of the two tones), at every sample offset. A buffer of any
/// length is searched block by block, so a strong signal in one place does not use up the sync peaks
/// tried elsewhere. Frames come out block by block, strongest sync first within a block; a repeated
/// message gives one result per frame.
// [@ANCHOR: msk144_decode]
pub fn decode(samples: &[f32], centre_hz: f32, tol_hz: f32) -> Vec<Decoded> {
    let mut out: Vec<Decoded> = Vec::new();
    let mut at = 0;
    loop {
        let end = (at + BLOCK).min(samples.len());
        for mut d in decode_block(&samples[at..end], centre_hz, tol_hz) {
            d.start += at;
            // The overlap of two blocks finds the same frame twice.
            if !out
                .iter()
                .any(|o| o.bits == d.bits && o.start.abs_diff(d.start) < PEAK_SEPARATION)
            {
                out.push(d);
            }
        }
        if end == samples.len() {
            return out;
        }
        at += BLOCK_STEP;
    }
}

/// `decode` for one block of audio.
// [@ANCHOR: ham_digital_modes:msk144_decode_block]
fn decode_block(samples: &[f32], centre_hz: f32, tol_hz: f32) -> Vec<Decoded> {
    if samples.len() < FRAME_SAMPLES {
        return Vec::new();
    }
    let tmpl = sync_template();
    let step = 25.0f32;
    let nfreq = (tol_hz / step).floor() as i32;
    let last = samples.len() - FRAME_SAMPLES;
    // Best sync metric at each start offset over all trial frequencies.
    let mut best = vec![(-1f32, 0usize); last + 1];
    let mut bands = Vec::new();
    for k in -nfreq..=nfreq {
        let fc = centre_hz as f64 + (k as f32 * step) as f64;
        let c = baseband(samples, fc);
        for (s, b) in best.iter_mut().enumerate() {
            let m = mag(correlate(&c, s, &tmpl)) + mag(correlate(&c, s + SYNC_GAP, &tmpl));
            if m > b.0 {
                *b = (m, bands.len());
            }
        }
        bands.push((fc, c));
    }
    let mut order: Vec<usize> = (0..=last).collect();
    order.sort_by(|&a, &b| best[b].0.total_cmp(&best[a].0));
    let mut taken: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for s in order {
        if taken.len() >= MAX_PEAKS {
            break;
        }
        if taken.iter().any(|&t| t.abs_diff(s) < PEAK_SEPARATION) {
            continue;
        }
        taken.push(s);
        // The coarse frequency is only a guess at low SNR: take the trial frequency whose
        // fine search is most coherent.
        let pick = (s.saturating_sub(2)..=(s + 2).min(last))
            .flat_map(|s2| bands.iter().map(move |(fc, c)| (s2, fc, c)))
            .map(|(s2, fc, c)| (fine_freq(c, s2, &tmpl), s2, *fc, c))
            .max_by(|x, y| x.0 .1.total_cmp(&y.0 .1))
            .unwrap();
        if let Some(d) = try_frame(pick.3, pick.1, pick.2, (pick.0).0, &tmpl) {
            out.push(d);
        }
    }
    out
}
