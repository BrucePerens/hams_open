// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4/FST4W receiver: candidate search in the spectrum of a whole T/R period, narrow-band baseband, synchronisation on the five
//! sync words, multi-symbol soft bits and belief-propagation decoding (docs/references/FST4_SPEC.md, "Receive"). Own implementation
//! written from that spec.

use super::ldpc::{bp_decode101, bp_decode74, osd_decode101, osd_decode74};
use super::{
    symbol_samples, unpack_wspr, CHANNEL_SYMBOLS, GRAY, SAMPLE_RATE, SYNC1, SYNC2, SYNC_AT,
};
use crate::ftx::unpack77;
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;

const FS: f64 = SAMPLE_RATE as f64;
const OSD_ORDER: usize = 2;
const OSD_MAX_ERRORS: usize = 48;
/// Smallest signal to noise ratio (in a bandwidth of one baud, as a power ratio) of the sent tones for an ordered-statistics decode to count.
const OSD_MIN_TONE_SNR: f64 = 0.3;

// [@ANCHOR: ham_digital_modes_fst4_mode]
/// Which of the two modes to listen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 77-bit messages, LDPC(240,101).
    Fst4,
    /// 50-bit beacon messages, LDPC(240,74).
    Fst4w,
}

// [@ANCHOR: ham_digital_modes_fst4_decode]
/// One decoded transmission.
#[derive(Clone, Debug, PartialEq)]
pub struct Decode {
    /// The message text.
    pub text: String,
    /// Frequency of tone 0, Hz.
    pub freq_hz: f64,
    /// Start of the transmission relative to its nominal start (1.0 s into the period, 0.5 s for 15 s), seconds.
    pub dt_s: f64,
    /// Signal to noise ratio in 2500 Hz, dB (estimated from the tone powers; saturates for strong signals).
    pub snr_db: f32,
}

// [@ANCHOR: fst4_decimation]
/// Decimation factor from 12 kHz to the narrow-band baseband, by period (symbols of 36 to 42 samples after it).
fn decimation(period_s: u32) -> Option<usize> {
    Some(match period_s {
        15 => 18,
        30 => 42,
        60 => 108,
        120 => 205,
        300 => 512,
        900 => 1664,
        1800 => 3360,
        _ => return None,
    })
}

// [@ANCHOR: fst4_lead_seconds]
/// Seconds from the start of the period to the nominal start of the transmission.
fn lead_seconds(period_s: u32) -> f64 {
    if period_s == 15 {
        0.5
    } else {
        1.0
    }
}

/// The record's spectrum: `audio` (zero padded or cut) of `nfft` samples through a forward FFT.
// [@ANCHOR: fst4_record_spectrum]
pub(crate) fn record_spectrum(audio: &[f32], nfft: usize) -> Vec<Complex32> {
    let mut buf: Vec<Complex32> = (0..nfft)
        .map(|i| Complex32::new(audio.get(i).copied().unwrap_or(0.0), 0.0))
        .collect();
    FftPlanner::<f32>::new()
        .plan_fft_forward(nfft)
        .process(&mut buf);
    buf
}

/// Frequencies (of tone 0) in `f_lo..=f_hi` worth trying, best first: the sum of the spectrum's power in four windows one baud wide
/// at the four tone positions, on a grid a quarter baud apart, compared with the median over the band; local maxima only.
// [@ANCHOR: fst4_candidates]
pub(crate) fn candidates(
    spec: &[Complex32],
    baud: f64,
    f_lo: f64,
    f_hi: f64,
    max: usize,
) -> Vec<f64> {
    let nfft = spec.len();
    let df = FS / nfft as f64;
    // Prefix sums of power over the positive-frequency half.
    let half = nfft / 2;
    let mut cum = Vec::with_capacity(half + 1);
    let mut acc = 0.0f64;
    cum.push(0.0);
    for s in &spec[..half] {
        acc += s.norm_sqr() as f64;
        cum.push(acc);
    }
    let window = |f: f64| -> f64 {
        let a = (((f - baud / 2.0) / df).round().max(0.0) as usize).min(half);
        let b = (((f + baud / 2.0) / df).round().max(0.0) as usize).min(half);
        cum[b] - cum[a]
    };
    let step = baud / 4.0;
    let n = ((f_hi - f_lo) / step).floor() as i64;
    if n < 1 {
        return Vec::new();
    }
    let score: Vec<f64> = (0..=n)
        .map(|i| {
            let f = f_lo + i as f64 * step;
            (0..4).map(|t| window(f + t as f64 * baud)).sum()
        })
        .collect();
    let mut sorted = score.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted[sorted.len() / 2].max(1e-30);
    let radius = (1.5 * baud / step).round() as usize;
    let mut peaks: Vec<(f64, f64)> = (0..score.len())
        .filter(|&i| {
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(score.len() - 1);
            score[i] / median > 1.08 && (lo..=hi).all(|j| score[j] <= score[i])
        })
        .map(|i| (score[i] / median, f_lo + i as f64 * step))
        .collect();
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    peaks.truncate(max);
    peaks.into_iter().map(|p| p.1).collect()
}

/// Baseband around `fc` Hz: the part of the record's spectrum within half of 12000 / `ndown` Hz of `fc`, shifted to zero and
/// transformed back, so one sample in `ndown` of the record's time at complex baseband (an analytic signal), with a raised-cosine
/// taper over the outer tenth of the band.
// [@ANCHOR: fst4_downsample]
pub(crate) fn downsample(spec: &[Complex32], ndown: usize, fc: f64) -> Vec<Complex32> {
    let nfft1 = spec.len();
    let nfft2 = nfft1 / ndown;
    let df = FS / nfft1 as f64;
    let kc = (fc / df).round() as i64;
    let mut b = vec![Complex32::new(0.0, 0.0); nfft2];
    let half = (nfft2 / 2) as i64;
    for i in -half..half {
        let k = kc + i;
        if k < 0 || k >= (nfft1 / 2) as i64 {
            continue;
        }
        let x = i.unsigned_abs() as f32 / half as f32;
        let w = if x > 0.9 {
            0.5 * (1.0 + (std::f32::consts::PI * (x - 0.9) / 0.1).cos())
        } else {
            1.0
        };
        b[i.rem_euclid(nfft2 as i64) as usize] = spec[k as usize] * w;
    }
    FftPlanner::<f32>::new()
        .plan_fft_inverse(nfft2)
        .process(&mut b);
    let scale = 1.0 / nfft1 as f32;
    for v in &mut b {
        *v *= scale;
    }
    b
}

/// The complex baseband of the two sync words at `nss` samples per symbol (centre of the four tones at 0 Hz, tone `t` at
/// `t - 1.5` baud), each 8 `nss` samples long, phase continuous.
// [@ANCHOR: fst4_sync_references]
fn sync_references(nss: usize) -> [Vec<Complex32>; 2] {
    let make = |word: &[u8; 8]| {
        let mut out = Vec::with_capacity(8 * nss);
        let mut phase = 0.0f64;
        for &t in word {
            let d = std::f64::consts::TAU * (t as f64 - 1.5) / nss as f64;
            for _ in 0..nss {
                out.push(Complex32::new(phase.cos() as f32, phase.sin() as f32));
                phase = (phase + d) % std::f64::consts::TAU;
            }
        }
        out
    };
    [make(&SYNC1), make(&SYNC2)]
}

// [@ANCHOR: ham_digital_modes_fst4_sync]
/// Where the transmission in baseband `c2` starts and how far off the carrier is.
#[derive(Clone, Copy, Debug)]
struct Sync {
    /// Sample (at the baseband rate) of the first symbol.
    start: usize,
    /// Offset of the signal's centre from the baseband's zero, Hz.
    offset_hz: f64,
    /// Sync score: sum over the five sync words of the magnitude of the coherent correlation.
    score: f64,
}

// [@ANCHOR: fst4_sync_score]
/// Sync score of the five sync words at `start` against reference words already rotated by a trial offset.
fn sync_score(c2: &[Complex32], start: usize, nss: usize, refs: &[Vec<Complex32>; 2]) -> f64 {
    let mut total = 0.0f64;
    for (sym, word) in SYNC_AT {
        let r = if *word == SYNC1 { &refs[0] } else { &refs[1] };
        let from = start + sym * nss;
        let seg = &c2[from..from + 8 * nss];
        let mut z = Complex32::new(0.0, 0.0);
        for (a, b) in seg.iter().zip(r) {
            z += *a * *b;
        }
        total += z.norm() as f64;
    }
    total
}

/// Search start sample and frequency offset for the best sync score: coarse in time (a quarter symbol) and frequency (1/16 baud
/// over +-1/2 baud), then fine (a sample, 1/64 baud).
// [@ANCHOR: fst4_sync_search]
fn sync_search(
    c2: &[Complex32],
    nss: usize,
    fs2: f64,
    baud: f64,
    max_start: usize,
) -> Option<Sync> {
    let frame = CHANNEL_SYMBOLS * nss;
    if c2.len() < frame {
        return None;
    }
    let max_start = max_start.min(c2.len() - frame);
    let base = sync_references(nss);
    // Conjugated reference words rotated by a trial offset (so the correlation is a plain dot product with the signal).
    let rotated = |off: f64| -> [Vec<Complex32>; 2] {
        let rot = |r: &Vec<Complex32>| -> Vec<Complex32> {
            r.iter()
                .enumerate()
                .map(|(n, v)| {
                    let a = std::f64::consts::TAU * off * n as f64 / fs2;
                    v.conj() * Complex32::new(a.cos() as f32, -a.sin() as f32)
                })
                .collect()
        };
        [rot(&base[0]), rot(&base[1])]
    };
    let mut best: Option<Sync> = None;
    let consider = |best: &mut Option<Sync>, start: usize, off: f64, score: f64| {
        if best.is_none_or(|b| score > b.score) {
            *best = Some(Sync {
                start,
                offset_hz: off,
                score,
            });
        }
    };
    let tstep = (nss / 4).max(1);
    for i in -8..=8 {
        let off = i as f64 * baud / 16.0;
        let refs = rotated(off);
        for start in (0..=max_start).step_by(tstep) {
            consider(&mut best, start, off, sync_score(c2, start, nss, &refs));
        }
    }
    let coarse = best?;
    for i in -4..=4 {
        let off = coarse.offset_hz + i as f64 * baud / 64.0;
        let refs = rotated(off);
        let lo = coarse.start.saturating_sub(tstep);
        let hi = (coarse.start + tstep).min(max_start);
        for start in lo..=hi {
            consider(&mut best, start, off, sync_score(c2, start, nss, &refs));
        }
    }
    best
}

/// Correlation of each of the 160 symbols with each of the four tones, for a signal at `sync`: the baseband is rotated to remove the
/// offset, each symbol is integrated against the four tones, and the result is multiplied by `(-1)^symbol` (the carrier advances
/// half a cycle in every symbol, whichever tone is sent) so that neighbouring symbols add coherently.
// [@ANCHOR: fst4_symbol_correlations]
fn symbol_correlations(c2: &[Complex32], sync: &Sync, nss: usize, fs2: f64) -> Vec<[Complex32; 4]> {
    let tone_ref: Vec<Vec<Complex32>> = (0..4)
        .map(|t| {
            (0..nss)
                .map(|n| {
                    let a = std::f64::consts::TAU * (t as f64 - 1.5) * n as f64 / nss as f64;
                    Complex32::new(a.cos() as f32, -a.sin() as f32)
                })
                .collect()
        })
        .collect();
    let mut out = Vec::with_capacity(CHANNEL_SYMBOLS);
    for k in 0..CHANNEL_SYMBOLS {
        let mut cs = [Complex32::new(0.0, 0.0); 4];
        for n in 0..nss {
            let idx = k * nss + n;
            let a = std::f64::consts::TAU * sync.offset_hz * idx as f64 / fs2;
            let y = c2[sync.start + idx] * Complex32::new(a.cos() as f32, -a.sin() as f32);
            for (c, r) in cs.iter_mut().zip(&tone_ref) {
                *c += y * r[n];
            }
        }
        if k % 2 == 1 {
            for c in &mut cs {
                *c = -*c;
            }
        }
        out.push(cs);
    }
    out
}

/// Soft bits for all 320 bits of the frame from groups of `nsym` (1, 2, 4 or 8) symbols (groups start at multiples of `nsym`): for
/// each bit, the largest coherent correlation magnitude over all tone sequences of the group that have the bit at 1 minus the
/// largest over those that have it at 0. Positive means 1. Divided by their rms (not the spread about the mean, as in WSJT-X).
// [@ANCHOR: fst4_bit_metrics]
fn bit_metrics(cs: &[[Complex32; 4]], nsym: usize) -> Vec<f32> {
    let nbits = 2 * nsym;
    let combos = 1usize << nbits;
    let mut out = vec![0f32; 2 * CHANNEL_SYMBOLS];
    let mut amp = vec![Complex32::new(0.0, 0.0); combos];
    for g in 0..CHANNEL_SYMBOLS / nsym {
        // Sum over the group's symbols of the correlation of the tone each combination sends there; combination bit pairs are
        // the Gray-coded tone labels, first symbol in the most significant position.
        for (c, a) in amp.iter_mut().enumerate() {
            let mut z = Complex32::new(0.0, 0.0);
            for i in 0..nsym {
                let label = (c >> (2 * (nsym - 1 - i))) & 3;
                z += cs[g * nsym + i][GRAY[label] as usize];
            }
            *a = z;
        }
        let mut max1 = vec![f32::MIN; nbits];
        let mut max0 = vec![f32::MIN; nbits];
        for (c, a) in amp.iter().enumerate() {
            let m = a.norm();
            for p in 0..nbits {
                let slot = if (c >> (nbits - 1 - p)) & 1 == 1 {
                    &mut max1[p]
                } else {
                    &mut max0[p]
                };
                if m > *slot {
                    *slot = m;
                }
            }
        }
        for p in 0..nbits {
            out[g * nbits + p] = max1[p] - max0[p];
        }
    }
    let rms = (out.iter().map(|v| v * v).sum::<f32>() / out.len() as f32).sqrt();
    if rms > 0.0 {
        for v in &mut out {
            *v /= rms;
        }
    }
    out
}

/// The 240 code word LLRs from the 320 frame bit metrics: the data symbols' bits, scaled.
// [@ANCHOR: fst4_data_llrs]
fn data_llrs(metrics: &[f32]) -> [f32; 240] {
    let mut llr = [0f32; 240];
    let mut d = 0;
    let mut k = 0;
    while k < CHANNEL_SYMBOLS {
        if SYNC_AT.iter().any(|(s, _)| *s == k) {
            k += 8;
            continue;
        }
        llr[2 * d] = 2.83 * metrics[2 * k];
        llr[2 * d + 1] = 2.83 * metrics[2 * k + 1];
        d += 1;
        k += 1;
    }
    llr
}

/// Decode every FST4 (or FST4W) transmission with tone 0 between `f_lo` and `f_hi` Hz in one T/R period of 12 kHz audio
/// (`period_s` seconds; shorter audio is padded with silence). Strongest candidates first, at most 20 tried; each is tried with
/// soft bits from groups of 1, 2, 4 and 8 symbols in turn. Empty for a period FST4 does not have.
// [@ANCHOR: fst4_decode]
pub fn decode(audio: &[f32], period_s: u32, mode: Mode, f_lo: f64, f_hi: f64) -> Vec<Decode> {
    let (Some(nsps), Some(ndown)) = (symbol_samples(period_s), decimation(period_s)) else {
        return Vec::new();
    };
    let nmax = period_s as usize * SAMPLE_RATE as usize;
    let nfft1 = nmax / ndown * ndown;
    let spec = record_spectrum(audio, nfft1);
    let baud = FS / nsps as f64;
    let (nss, fs2) = (nsps / ndown, FS / ndown as f64);
    let lead = lead_seconds(period_s);
    let max_start = ((lead + 2.0) * fs2) as usize;
    let mut found: Vec<Decode> = Vec::new();
    for f0 in candidates(&spec, baud, f_lo, f_hi, 20) {
        let fc = f0 + 1.5 * baud;
        let c2 = downsample(&spec, ndown, fc);
        let Some(sync) = sync_search(&c2, nss, fs2, baud, max_start) else {
            continue;
        };
        let cs = symbol_correlations(&c2, &sync, nss, fs2);
        for nsym in [1, 2, 4, 8] {
            let llr = data_llrs(&bit_metrics(&cs, nsym));
            let mut text = match mode {
                Mode::Fst4 => bp_decode101(&llr, 30).and_then(|(m, _)| unpack77(&m)),
                Mode::Fst4w => bp_decode74(&llr, 30).and_then(|(m, _)| unpack_wspr(&m)),
            };
            let mut by_osd = false;
            if text.is_none() && nsym == 8 {
                by_osd = true;
                text = match mode {
                    Mode::Fst4 => osd_decode101(&llr, OSD_ORDER, OSD_MAX_ERRORS)
                        .and_then(|(m, _)| unpack77(&m)),
                    Mode::Fst4w => osd_decode74(&llr, OSD_ORDER, OSD_MAX_ERRORS)
                        .and_then(|(m, _)| unpack_wspr(&m)),
                };
            }
            let Some(text) = text else { continue };
            let tones = match mode {
                Mode::Fst4 => super::tones(&text),
                Mode::Fst4w => super::tones_wspr(&text),
            };
            let Some(tones) = tones else { continue };
            let ratio = tone_snr(&cs, &tones);
            // Ordered-statistics decoding has no CRC to reject a wrong word; a real signal has its tones above the noise.
            if by_osd && ratio < OSD_MIN_TONE_SNR {
                continue;
            }
            if !found.iter().any(|d| d.text == text) {
                found.push(Decode {
                    text,
                    freq_hz: fc + sync.offset_hz - 1.5 * baud,
                    dt_s: sync.start as f64 / fs2 - lead,
                    snr_db: (10.0 * (ratio * baud / 2500.0).log10()) as f32,
                });
            }
            break;
        }
    }
    found
}

/// Signal to noise ratio in a bandwidth of one baud from the correlations and the tones that were sent: mean power at the sent tone minus
/// the mean at the three others (noise only), over the latter; at least 1e-3.
// [@ANCHOR: fst4_tone_snr]
fn tone_snr(cs: &[[Complex32; 4]], tones: &[u8; CHANNEL_SYMBOLS]) -> f64 {
    let (mut sig, mut noise) = (0.0f64, 0.0f64);
    for (c, &t) in cs.iter().zip(tones) {
        for (i, v) in c.iter().enumerate() {
            if i == t as usize {
                sig += v.norm_sqr() as f64;
            } else {
                noise += v.norm_sqr() as f64;
            }
        }
    }
    let n = CHANNEL_SYMBOLS as f64;
    let (sig, noise) = (sig / n, noise / (3.0 * n));
    ((sig - noise) / noise).max(1e-3)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: fst4_decimation]
    #[test]
    fn decimation_leaves_36_to_42_samples_a_symbol() {
        for period in [15, 30, 60, 120, 300, 900, 1800] {
            let per_symbol = symbol_samples(period).unwrap() / decimation(period).unwrap();
            assert!((36..=42).contains(&per_symbol), "{period}: {per_symbol}");
        }
        assert_eq!(decimation(45), None);
    }

    // Tests [@ANCHOR: fst4_lead_seconds]
    #[test]
    fn lead_seconds_is_shorter_for_the_15_second_period() {
        assert_eq!(lead_seconds(15), 0.5);
        assert_eq!(lead_seconds(30), 1.0);
        assert_eq!(lead_seconds(1800), 1.0);
    }

    // Tests [@ANCHOR: fst4_sync_score]
    #[test]
    fn sync_score_sums_the_five_sync_word_correlations() {
        let nss = 2;
        let word = vec![Complex32::new(1.0, 0.0); 8 * nss];
        let refs = [word.clone(), word];
        let mut c2 = vec![Complex32::new(0.0, 0.0); 3 + 160 * nss];
        assert_eq!(sync_score(&c2, 3, nss, &refs), 0.0);
        for (sym, _) in SYNC_AT {
            c2[3 + sym * nss..][..8 * nss].fill(Complex32::new(0.0, 1.0));
        }
        assert_eq!(sync_score(&c2, 3, nss, &refs), (5 * 8 * nss) as f64);
    }
}
