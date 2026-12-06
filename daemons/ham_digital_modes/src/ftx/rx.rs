// SPDX-License-Identifier: AGPL-3.0-or-later
//! Receive engine shared by FT8 and FT4: sync search over the Costas words, per-symbol soft
//! metrics, shared LDPC decoder (docs/references/FT4_SPEC.md, FT8_RX_SPEC.md). Both modes are
//! 12 kHz, M-ary FSK with tone spacing equal to the baud rate, and differ only in the `Mode`
//! parameters.

use super::ldpc::{bp_decode, osd_decode};

const FS: f64 = 12_000.0;

/// What differs between FT8 and FT4 on receive.
// [@ANCHOR: ftx_rx_mode_struct]
pub struct Mode {
    /// Samples per symbol (tone spacing and baud rate are `12000 / nsps` Hz).
    pub nsps: usize,
    /// Channel symbols per transmission.
    pub nn: usize,
    /// Tones per symbol.
    pub ntones: usize,
    /// Sync words: first symbol of each and its tone sequence.
    pub sync: &'static [(usize, &'static [usize])],
    /// Map from a data symbol's bit value (first bit most significant) to its tone.
    pub gray: &'static [u8],
    /// Spectrogram bins per tone spacing.
    pub bin_div: usize,
    /// Minimum sync-power fraction for a candidate (noise is `1/ntones`).
    pub sync_min: f32,
    /// Candidates closer than this many bins (and 4 hops) to a stronger one are dropped.
    pub sup_bins: usize,
    /// Candidates tried per slot.
    pub max_cands: usize,
    /// Ordered-statistics fallback after belief propagation fails: the smallest sync fraction
    /// and the largest discrepancy fraction it accepts (`None` = belief propagation only).
    pub osd: Option<(f64, f32)>,
}

/// A decoded signal as found by the engine.
#[derive(Clone, Debug)]
pub struct Found {
    pub text: String,
    /// Frequency of tone 0, Hz.
    pub freq: f64,
    /// Sample index of the first symbol (can be negative).
    pub start: i64,
    /// Sync fraction, noise is `1/ntones`.
    pub sync: f32,
    /// Signal-to-noise ratio in 2500 Hz, dB.
    pub snr_db: f64,
}

impl Mode {
    // [@ANCHOR: ftx_df]
    fn df(&self) -> f64 {
        FS / self.nsps as f64
    }
    // [@ANCHOR: ftx_hop]
    fn hop(&self) -> usize {
        self.nsps / 4
    }
    // [@ANCHOR: ftx_bin]
    fn bin(&self) -> f64 {
        self.df() / self.bin_div as f64
    }
    // [@ANCHOR: ftx_bits]
    fn bits(&self) -> usize {
        self.ntones.trailing_zeros() as usize
    }
    // [@ANCHOR: ftx_is_sync]
    fn is_sync(&self, k: usize) -> bool {
        self.sync
            .iter()
            .any(|&(s, w)| (s..s + w.len()).contains(&k))
    }
}

/// Complex amplitude of tone frequency `f` over `nsps` samples starting at `start`.
// [@ANCHOR: ftx_rx_tone_amp]
fn tone_amp(m: &Mode, x: &[f32], start: i64, f: f64) -> (f64, f64) {
    let w = 2.0 * std::f64::consts::PI * f / FS;
    let (rs, rc) = w.sin_cos();
    let (mut cr, mut ci) = (1.0f64, 0.0f64);
    let (mut re, mut im) = (0.0, 0.0);
    for n in 0..m.nsps {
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

/// Power spectrogram: `p[bin][frame]` is the power of frequency `f_lo + bin*bin_spacing` over the
/// `nsps` samples starting at `frame*hop`.
///
/// Mixing the slot down by `f_lo` makes bin `b` of a zero-padded FFT of `nsps * bin_div` points
/// (spacing `FS / (nsps * bin_div)` = `bin()`) the same rectangular-window DFT value the direct
/// per-bin sum gives; only the unobservable common phase differs.
// [@ANCHOR: ftx_rx_spectrogram]
fn spectrogram(m: &Mode, x: &[f32], f_lo: f64, nbins: usize) -> Vec<Vec<f32>> {
    use rustfft::num_complex::Complex64;
    let (nsps, hop) = (m.nsps, m.hop());
    let nframes = x.len().saturating_sub(nsps) / hop + 1;
    let nfft = nsps * m.bin_div;
    let fft = rustfft::FftPlanner::<f64>::new().plan_fft_forward(nfft);
    let w = -2.0 * std::f64::consts::PI * f_lo / FS;
    let y: Vec<Complex64> = x
        .iter()
        .enumerate()
        .map(|(n, &v)| Complex64::from_polar(v as f64, w * n as f64))
        .collect();
    let mut out = vec![vec![0.0f32; nframes]; nbins];
    let mut buf = vec![Complex64::new(0.0, 0.0); nfft];
    for t in 0..nframes {
        buf[..nsps].copy_from_slice(&y[t * hop..t * hop + nsps]);
        buf[nsps..].fill(Complex64::new(0.0, 0.0));
        fft.process(&mut buf);
        for (b, row) in out.iter_mut().enumerate() {
            row[t] = buf[b % nfft].norm_sqr() as f32;
        }
    }
    out
}

/// Sync score of a candidate on the spectrogram: sync-tone power over all-tone power.
// [@ANCHOR: ftx_rx_grid_sync]
fn grid_sync(m: &Mode, p: &[Vec<f32>], t: usize, b: usize) -> f32 {
    let (mut s, mut all) = (0.0f32, 0.0f32);
    for &(k0, word) in m.sync {
        for (i, &want) in word.iter().enumerate() {
            let fr = t + 4 * (k0 + i);
            for tone in 0..m.ntones {
                let v = p[b + m.bin_div * tone][fr];
                all += v;
                if tone == want {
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

/// The tone amplitudes of each channel symbol for a candidate start (samples) and tone-0 frequency.
// [@ANCHOR: ftx_rx_amps]
fn amps(m: &Mode, x: &[f32], start: i64, f0: f64) -> Vec<Vec<f64>> {
    (0..m.nn)
        .map(|k| {
            (0..m.ntones)
                .map(|t| {
                    let (re, im) =
                        tone_amp(m, x, start + (k * m.nsps) as i64, f0 + t as f64 * m.df());
                    (re * re + im * im).sqrt()
                })
                .collect()
        })
        .collect()
}

/// Sync power fraction and mean signal / noise tone power, from exact amplitudes of the sync
/// symbols only.
// [@ANCHOR: ftx_rx_amp_sync]
fn amp_sync(m: &Mode, x: &[f32], start: i64, f0: f64) -> (f64, f64, f64) {
    let (mut s, mut all, mut n) = (0.0, 0.0, 0usize);
    for &(k0, word) in m.sync {
        for (i, &want) in word.iter().enumerate() {
            for t in 0..m.ntones {
                let (re, im) = tone_amp(
                    m,
                    x,
                    start + ((k0 + i) * m.nsps) as i64,
                    f0 + t as f64 * m.df(),
                );
                let v = re * re + im * im;
                all += v;
                if t == want {
                    s += v;
                }
            }
            n += 1;
        }
    }
    if all <= 0.0 {
        return (0.0, 0.0, 0.0);
    }
    let sig = s / n as f64;
    let noise = (all - s) / (n * (m.ntones - 1)) as f64;
    (s / all, sig, noise)
}

/// Log-likelihood ratios (positive = bit 1) from tone amplitudes: for each bit of a data symbol,
/// the strongest tone consistent with 1 minus the strongest consistent with 0, normalised to unit
/// RMS and scaled.
// [@ANCHOR: ftx_rx_llr]
fn llr(m: &Mode, a: &[Vec<f64>], scale: f64) -> [f32; 174] {
    let nb = m.bits();
    let mut raw = Vec::with_capacity(174);
    for k in (0..m.nn).filter(|&k| !m.is_sync(k)) {
        for bit in 0..nb {
            let (mut m1, mut m0) = (0.0f64, 0.0f64);
            for (tone, &amp) in a[k].iter().enumerate() {
                let v = m.gray.iter().position(|&g| g as usize == tone).unwrap();
                if (v >> (nb - 1 - bit)) & 1 == 1 {
                    m1 = m1.max(amp);
                } else {
                    m0 = m0.max(amp);
                }
            }
            raw.push(m1 - m0);
        }
    }
    let mean = raw.iter().map(|v| v * v).sum::<f64>() / raw.len() as f64;
    let sd = mean.sqrt().max(1e-12);
    let mut o = [0.0f32; 174];
    for (d, r) in o.iter_mut().zip(raw.iter()) {
        *d = (r / sd * scale) as f32;
    }
    o
}

/// Decode every signal of mode `m` found in 12 kHz audio (one slot) with tone 0 between `f_lo`
/// and `f_hi` Hz. `finish` turns the 77 decoded bits into message text (FT4 unscrambles first).
// [@ANCHOR: ftx_rx_decode]
pub fn decode(
    m: &Mode,
    x: &[f32],
    f_lo: f64,
    f_hi: f64,
    finish: &mut dyn FnMut(&[u8; 77]) -> Option<String>,
) -> Vec<Found> {
    // A reversed or non-finite range finds nothing (the old FT4 decoder underflowed `nbins - width` and panicked on it).
    if x.len() < m.nn * m.nsps || !(f_lo.is_finite() && f_hi.is_finite() && f_hi > f_lo) {
        return vec![];
    }
    let span = (m.ntones - 1) as f64 * m.df() + m.df();
    let nbins = ((f_hi - f_lo + span) / m.bin()).ceil() as usize + 1;
    let p = spectrogram(m, x, f_lo, nbins);
    let nframes = p[0].len();
    let need = 4 * (m.nn - 1);
    if nframes <= need {
        return vec![];
    }
    let width = m.bin_div * (m.ntones - 1);
    if nbins <= width + 1 {
        return vec![];
    }
    let nb0 = ((f_hi - f_lo) / m.bin()).floor() as usize + 1;
    let mut cands: Vec<(f32, usize, usize)> = vec![];
    for b in 0..nb0.min(nbins - width - 1) {
        for t in 0..nframes - need {
            let s = grid_sync(m, &p, t, b);
            if s > m.sync_min {
                cands.push((s, t, b));
            }
        }
    }
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<(f32, usize, usize)> = vec![];
    for c in cands {
        if kept.iter().all(|k| {
            (k.1 as i64 - c.1 as i64).abs() > 4
                || (k.2 as i64 - c.2 as i64).abs() > m.sup_bins as i64
        }) {
            kept.push(c);
            if kept.len() >= m.max_cands {
                break;
            }
        }
    }
    let hop = m.hop() as i64;
    let mut out: Vec<Found> = vec![];
    for (_, t, b) in kept {
        let (t0, f0) = (t as i64 * hop, f_lo + b as f64 * m.bin());
        // Refine time (+-hop/2) and frequency (+-bin/2) on the exact sync score.
        let mut best = ((-1.0f64, 0.0, 0.0), t0, f0);
        for i in -3..=3 {
            for j in -2..=2 {
                let (dt, df) = (i * hop / 6, j as f64 * m.bin() / 4.0);
                let s = amp_sync(m, x, t0 + dt, f0 + df);
                if s.0 > best.0 .0 {
                    best = (s, t0 + dt, f0 + df);
                }
            }
        }
        let a = amps(m, x, best.1, best.2);
        let (_, sig, noise) = best.0;
        let snr = 10.0 * ((sig - noise).max(1e-9 * noise) / noise.max(1e-30)).log10()
            - 10.0 * (2500.0 / m.df()).log10();
        let llrs = [1.5, 2.5, 4.0].map(|scale| llr(m, &a, scale));
        let bits = llrs.iter().find_map(|l| bp_decode(l, 40)).or_else(|| {
            // Ordered-statistics fallback for what belief propagation cannot reach. A strong signal
            // leaks into candidates a few tones and symbols away, and those can produce a chance
            // CRC match, so it needs a strong sync match, a small discrepancy, and no decoded
            // signal within 8 tones that is more than 6 dB stronger.
            let (min_sync, max_frac) = m.osd?;
            let shadowed = out
                .iter()
                .any(|d| (d.freq - best.2).abs() < 8.0 * m.df() && d.snr_db - snr > 6.0);
            if best.0 .0 < min_sync || shadowed {
                return None;
            }
            osd_decode(&llrs[1], 2)
                .filter(|r| r.1 <= max_frac)
                .map(|r| r.0)
        });
        if let Some(text) = bits.and_then(|b| finish(&b)) {
            if !out.iter().any(|d| d.text == text) {
                out.push(Found {
                    text,
                    freq: best.2,
                    start: best.1,
                    sync: best.0 .0 as f32,
                    snr_db: snr,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The direct per-bin recurrence the FFT spectrogram replaced (reference for the pin test).
    fn spectrogram_direct(m: &Mode, x: &[f32], f_lo: f64, nbins: usize) -> Vec<Vec<f32>> {
        let (nsps, hop) = (m.nsps, m.hop());
        let nframes = x.len().saturating_sub(nsps) / hop + 1;
        let mut out = Vec::with_capacity(nbins);
        let mut cum = vec![(0.0f64, 0.0f64); x.len() + 1];
        for b in 0..nbins {
            let w = 2.0 * std::f64::consts::PI * (f_lo + b as f64 * m.bin()) / FS;
            let (rs, rc) = w.sin_cos();
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            let (mut ar, mut ai) = (0.0f64, 0.0f64);
            for (n, &v) in x.iter().enumerate() {
                ar += v as f64 * cr;
                ai -= v as f64 * ci;
                cum[n + 1] = (ar, ai);
                let (nr, ni) = (cr * rc - ci * rs, cr * rs + ci * rc);
                cr = nr;
                ci = ni;
                if n & 1023 == 1023 {
                    let mag = (cr * cr + ci * ci).sqrt();
                    cr /= mag;
                    ci /= mag;
                }
            }
            out.push(
                (0..nframes)
                    .map(|t| {
                        let (a, b2) = (cum[t * hop + nsps], cum[t * hop]);
                        let (dr, di) = (a.0 - b2.0, a.1 - b2.1);
                        (dr * dr + di * di) as f32
                    })
                    .collect(),
            );
        }
        out
    }

    fn mode(nsps: usize, bin_div: usize) -> Mode {
        Mode {
            nsps,
            nn: 79,
            ntones: 8,
            sync: &[],
            gray: &[],
            bin_div,
            sync_min: 0.2,
            sup_bins: 2,
            max_cands: 1,
            osd: None,
        }
    }

    // Tests [@ANCHOR: ftx_rx_spectrogram]
    #[test]
    fn fft_spectrogram_matches_the_direct_one() {
        // Fixed input: noise from an LCG plus two tones, an off-grid `f_lo`.
        let mut s = 12345u64;
        let x: Vec<f32> = (0..30_000)
            .map(|n| {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let noise = ((s >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.4;
                let t = n as f32 / 12_000.0;
                noise
                    + (2.0 * std::f32::consts::PI * 613.7 * t).sin()
                    + 0.3 * (2.0 * std::f32::consts::PI * 1042.1 * t).sin()
            })
            .collect();
        for (nsps, div, f_lo, nbins) in [(1920, 2, 517.3, 60), (576, 4, 301.9, 90)] {
            let m = mode(nsps, div);
            let (a, b) = (
                spectrogram(&m, &x, f_lo, nbins),
                spectrogram_direct(&m, &x, f_lo, nbins),
            );
            assert_eq!((a.len(), a[0].len()), (b.len(), b[0].len()));
            let peak = b.iter().flatten().fold(0.0f32, |p, &v| p.max(v));
            let worst = a
                .iter()
                .flatten()
                .zip(b.iter().flatten())
                .fold(0.0f32, |w, (&p, &q)| w.max((p - q).abs()));
            assert!(
                worst <= 1e-4 * peak,
                "nsps {nsps}: worst {worst} peak {peak}"
            );
        }
    }
}
