// SPDX-License-Identifier: AGPL-3.0-or-later
//! Receive engine shared by FT8 and FT4: sync search over the Costas words, per-symbol soft
//! metrics, shared LDPC decoder (docs/references/FT4_SPEC.md, FT8_RX_SPEC.md). Both modes are
//! 12 kHz, M-ary FSK with tone spacing equal to the baud rate, and differ only in the `Mode`
//! parameters.

use super::ldpc::{bp_decode, osd_decode};

const FS: f64 = 12_000.0;

/// Search passes per slot at most: each later pass searches the audio with the signals found so far subtracted.
const PASSES: usize = 3;
/// Samples per window in which a subtracted signal's complex gain is held fitted.
const GAIN_WINDOW: usize = 6000;

// [@ANCHOR: ham_digital_modes_ftx_baseband]
/// Complex baseband samples (real, imaginary).
pub type Baseband = Vec<(f32, f32)>;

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
    /// Complex baseband of the signal for 77 decoded bits (tone 0 at 0 Hz, unit amplitude, 12 kHz)
    /// and the index in it where symbol 0 starts.
    pub baseband: fn(&[u8; 77]) -> (Baseband, usize),
}

// [@ANCHOR: ham_digital_modes_ftx_found]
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
    /// The decoded message bits, as handed to `finish`.
    pub bits: [u8; 77],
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

/// Complex tone amplitudes of each channel symbol, all referred to one carrier phase. A tone's
/// phase advances by a whole number of cycles per symbol, so only the carrier `f0` needs
/// correcting for the start of each symbol; after that amplitudes of neighbouring symbols can be
/// added coherently.
// [@ANCHOR: ftx_rx_amps_complex]
fn amps_complex(m: &Mode, x: &[f32], start: i64, f0: f64) -> Vec<Vec<(f64, f64)>> {
    (0..m.nn)
        .map(|k| {
            let (s, c) = (-2.0 * std::f64::consts::PI * f0 * (k * m.nsps) as f64 / FS).sin_cos();
            (0..m.ntones)
                .map(|t| {
                    let (re, im) =
                        tone_amp(m, x, start + (k * m.nsps) as i64, f0 + t as f64 * m.df());
                    (re * c - im * s, re * s + im * c)
                })
                .collect()
        })
        .collect()
}

/// Tone-0 frequency refined on the data-free part of the signal: the Costas symbols' complex
/// amplitudes, summed coherently over each sync word, are largest at the right frequency.
// [@ANCHOR: ftx_rx_refine_freq]
fn refine_freq(m: &Mode, x: &[f32], start: i64, f0: f64) -> f64 {
    let score = |f: f64| -> f64 {
        m.sync
            .iter()
            .map(|&(k0, word)| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, &want) in word.iter().enumerate() {
                    let k = k0 + i;
                    let (s, c) =
                        (-2.0 * std::f64::consts::PI * f * (k * m.nsps) as f64 / FS).sin_cos();
                    let (a, b) =
                        tone_amp(m, x, start + (k * m.nsps) as i64, f + want as f64 * m.df());
                    re += a * c - b * s;
                    im += a * s + b * c;
                }
                re * re + im * im
            })
            .sum()
    };
    let (mut f, mut best) = (f0, score(f0));
    for step in [0.2, 0.1, 0.05] {
        for d in [-step, step] {
            let s = score(f + d);
            if s > best {
                (f, best) = (f + d, s);
                break;
            }
        }
    }
    f
}

/// Like `llr`, but each group of `nsym` neighbouring data symbols is judged together: for every
/// combination of their tones, the magnitude of the coherent sum of their complex amplitudes;
/// a bit's value is the best combination with it set minus the best with it clear. A run of data
/// symbols that does not divide evenly ends with a shorter group.
// [@ANCHOR: ftx_rx_llr_coherent]
fn llr_coherent(m: &Mode, a: &[Vec<(f64, f64)>], nsym: usize, scale: f64) -> [f32; 174] {
    let nb = m.bits();
    let data: Vec<usize> = (0..m.nn).filter(|&k| !m.is_sync(k)).collect();
    let value: Vec<usize> = (0..m.ntones)
        .map(|t| m.gray.iter().position(|&g| g as usize == t).unwrap())
        .collect();
    let mut raw = Vec::with_capacity(174);
    let mut i = 0;
    while i < data.len() {
        // A group is symbols that follow one another directly.
        let mut g = 1;
        while g < nsym && i + g < data.len() && data[i + g] == data[i + g - 1] + 1 {
            g += 1;
        }
        let ks = &data[i..i + g];
        let combos = m.ntones.pow(g as u32);
        let mut best = vec![[0.0f64; 2]; g * nb];
        for combo in 0..combos {
            let (mut re, mut im, mut rest, mut v) = (0.0, 0.0, combo, 0usize);
            let mut tones = [0usize; 4];
            for j in 0..g {
                tones[j] = rest % m.ntones;
                rest /= m.ntones;
                let (r, q) = a[ks[j]][tones[j]];
                re += r;
                im += q;
                v = (v << nb) | value[tones[j]];
            }
            let mag = (re * re + im * im).sqrt();
            for (b, slot) in best.iter_mut().enumerate() {
                let bit = (v >> (g * nb - 1 - b)) & 1;
                slot[bit] = slot[bit].max(mag);
            }
        }
        raw.extend(best.iter().map(|s| s[1] - s[0]));
        i += g;
    }
    let mean = raw.iter().map(|v| v * v).sum::<f64>() / raw.len() as f64;
    let sd = mean.sqrt().max(1e-12);
    let mut o = [0.0f32; 174];
    for (d, r) in o.iter_mut().zip(raw.iter()) {
        *d = (r / sd * scale) as f32;
    }
    o
}

/// An ordered-statistics result is refused when more of the 174 bits than this contradict the signs of the values it was
/// decoded from (WSJT-X's `nharderrors` limit). A small `max_frac` alone is not enough: a strong signal that is not this
/// mode's, or one cut off by the slot window, leaves values whose wrong bits all have small magnitudes, and 43 to 64 wrong
/// bits passed it as a message nobody sent. Real signals in this crate's tests need 19 to 26.
const OSD_MAX_HARD_ERRORS: usize = 36;

/// How many of the codeword bits of `msg` disagree with the signs of `llr`.
// [@ANCHOR: ftx_rx_hard_errors]
fn hard_errors(llr: &[f32; 174], msg: &[u8; 77]) -> usize {
    let word = super::ldpc::encode174(msg);
    llr.iter()
        .zip(word.iter())
        .filter(|(v, &b)| (**v > 0.0) != (b == 1))
        .count()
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
    let mut out: Vec<Found> = vec![];
    let mut residue = x.to_vec();
    // The first pass searches everywhere. Subtracting a signal changes the audio only within its
    // own band and its sidelobes, so later passes search only candidates whose band overlaps that
    // of a signal the pass before found; the rest would repeat the earlier work.
    let mut near: Option<Vec<f64>> = None;
    for _ in 0..PASSES {
        let before = out.len();
        decode_pass(m, &residue, f_lo, f_hi, finish, &mut out, near.as_deref());
        if out.len() == before {
            break;
        }
        for f in &out[before..] {
            subtract(m, &mut residue, f);
        }
        near = Some(out[before..].iter().map(|f| f.freq).collect());
    }
    out
}

/// One search of `x` for signals the earlier passes (`out`) did not find; adds them to `out`.
// [@ANCHOR: ftx_rx_decode_pass]
fn decode_pass(
    m: &Mode,
    x: &[f32],
    f_lo: f64,
    f_hi: f64,
    finish: &mut dyn FnMut(&[u8; 77]) -> Option<String>,
    out: &mut Vec<Found>,
    near: Option<&[f64]>,
) {
    // A reversed or non-finite range finds nothing (the old FT4 decoder underflowed `nbins - width` and panicked on it).
    if x.len() < m.nn * m.nsps || !(f_lo.is_finite() && f_hi.is_finite() && f_hi > f_lo) {
        return;
    }
    // Nothing above Nyquist exists in 12 kHz audio; an absurd `f_hi` must not size the spectrogram.
    // Likewise below 0 Hz: a -1e9 Hz low edge sized the same gigabin spectrogram.
    let (f_lo, f_hi) = (f_lo.max(0.0), f_hi.min(FS / 2.0));
    if f_hi <= f_lo {
        return;
    }
    let span = (m.ntones - 1) as f64 * m.df() + m.df();
    let nbins = ((f_hi - f_lo + span) / m.bin()).ceil() as usize + 1;
    let p = spectrogram(m, x, f_lo, nbins);
    let nframes = p[0].len();
    let need = 4 * (m.nn - 1);
    if nframes <= need {
        return;
    }
    let width = m.bin_div * (m.ntones - 1);
    if nbins <= width + 1 {
        return;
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
    let reach = (m.ntones + 1) as f64 * m.df();
    for c in cands {
        let f_c = f_lo + c.2 as f64 * m.bin();
        if near.is_some_and(|n| n.iter().all(|f| (f - f_c).abs() >= reach)) {
            continue;
        }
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
    for (_, t, b) in kept {
        let (t0, f0) = (t as i64 * hop, f_lo + b as f64 * m.bin());
        // What an earlier pass decoded and subtracted leaves only residue at its own place.
        if out
            .iter()
            .any(|d| (d.freq - f0).abs() < m.bin() && (d.start - t0).abs() < 2 * hop)
        {
            continue;
        }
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
        // Fine frequency first: coherent metrics need the phase right over several symbols.
        best.2 = refine_freq(m, x, best.1, best.2);
        let ac = amps_complex(m, x, best.1, best.2);
        let a: Vec<Vec<f64>> = ac
            .iter()
            .map(|k| k.iter().map(|&(r, q)| (r * r + q * q).sqrt()).collect())
            .collect();
        let (_, sig, noise) = best.0;
        let snr = 10.0 * ((sig - noise).max(1e-9 * noise) / noise.max(1e-30)).log10()
            - 10.0 * (2500.0 / m.df()).log10();
        let llrs = [1.5, 2.5, 4.0].map(|scale| llr(m, &a, scale));
        let multi: Vec<[f32; 174]> = [2, 3]
            .iter()
            .map(|&n| llr_coherent(m, &ac, n, 3.0))
            .collect();
        let found = llrs
            .iter()
            .chain(multi.iter())
            .find_map(|l| bp_decode(l, 40))
            .or_else(|| {
                // Ordered-statistics fallback for what belief propagation cannot reach. A strong signal
                // leaks into candidates a few tones and symbols away, and those can produce a chance
                // CRC match, so it needs a strong sync match, a small discrepancy, and no decoded
                // signal within 8 tones that is stronger (a lookalike 5.7 dB under a clean FT4 signal got past a 6 dB margin).
                let (min_sync, max_frac) = m.osd?;
                let shadowed = out
                    .iter()
                    .any(|d| (d.freq - best.2).abs() < 8.0 * m.df() && d.snr_db > snr);
                if best.0 .0 < min_sync || shadowed {
                    return None;
                }
                osd_decode(&multi[1], 2)
                    .filter(|r| {
                        r.1 <= max_frac && hard_errors(&multi[1], &r.0) <= OSD_MAX_HARD_ERRORS
                    })
                    .map(|r| r.0)
            });
        if let Some((bits, text)) = found.and_then(|b| finish(&b).map(|t| (b, t))) {
            if !out.iter().any(|d| d.text == text) {
                out.push(Found {
                    text,
                    freq: best.2,
                    start: best.1,
                    sync: best.0 .0 as f32,
                    snr_db: snr,
                    bits,
                });
            }
        }
    }
}

/// Correlation of `x` with the baseband signal `c` (whose sample 0 is at `x[at]`) mixed up to
/// `f0` Hz, in windows of `GAIN_WINDOW` samples: per window the sum of `x * conj(c * carrier)` and
/// the window's energy `sum |c|^2`, plus the window's centre in `c`'s index.
// [@ANCHOR: ftx_rx_window_corr]
fn window_corr(x: &[f32], c: &[(f32, f32)], at: i64, f0: f64) -> Vec<((f64, f64), f64, f64)> {
    let w = 2.0 * std::f64::consts::PI * f0 / FS;
    let mut out = vec![];
    let mut n0 = 0;
    while n0 < c.len() {
        let n1 = (n0 + GAIN_WINDOW).min(c.len());
        let (mut pr, mut pi, mut e) = (0.0f64, 0.0f64, 0.0f64);
        for (n, &(cr, ci)) in c.iter().enumerate().take(n1).skip(n0) {
            let i = at + n as i64;
            let (cr, ci) = (cr as f64, ci as f64);
            e += cr * cr + ci * ci;
            if i < 0 || i as usize >= x.len() {
                continue;
            }
            // x * conj(c) * e^{-j w i}
            let (sn, co) = (w * i as f64).sin_cos();
            let v = x[i as usize] as f64;
            pr += v * (cr * co - ci * sn);
            pi -= v * (cr * sn + ci * co);
        }
        out.push(((pr, pi), e, (n0 + n1) as f64 / 2.0));
        n0 = n1;
    }
    out
}

/// How well the baseband signal `c` at start `at` and frequency `f0` explains `x`, summed over
/// windows so a slowly drifting phase does not matter.
fn fit_score(x: &[f32], c: &[(f32, f32)], at: i64, f0: f64) -> f64 {
    window_corr(x, c, at, f0)
        .iter()
        .map(|&((pr, pi), e, _)| (pr * pr + pi * pi) / e.max(1e-30))
        .sum()
}

/// Remove decoded signal `f` from `x`: rebuild its waveform, refine its time and frequency on the
/// audio, fit its complex gain (amplitude and phase) in windows, and subtract.
// [@ANCHOR: ftx_rx_subtract]
fn subtract(m: &Mode, x: &mut [f32], f: &Found) {
    let (c, lead) = (m.baseband)(&f.bits);
    let (mut at, mut f0) = (f.start - lead as i64, f.freq);
    let mut best = fit_score(x, &c, at, f0);
    for (dt, df) in [(16i64, 0.3f64), (4, 0.1), (1, 0.03)] {
        for _ in 0..3 {
            let mut moved = false;
            for d in [-dt, dt] {
                let s = fit_score(x, &c, at + d, f0);
                if s > best {
                    (best, at, moved) = (s, at + d, true);
                    break;
                }
            }
            for d in [-df, df] {
                let s = fit_score(x, &c, at, f0 + d);
                if s > best {
                    (best, f0, moved) = (s, f0 + d, true);
                    break;
                }
            }
            if !moved {
                break;
            }
        }
    }
    // Gain per window: |g| and unwrapped phase, interpolated linearly between window centres.
    let mut gains: Vec<(f64, f64, f64)> = vec![];
    let mut prev = 0.0f64;
    for ((pr, pi), e, centre) in window_corr(x, &c, at, f0) {
        if e <= 0.0 {
            continue;
        }
        let (mag, mut ph) = (2.0 * (pr * pr + pi * pi).sqrt() / e, pi.atan2(pr));
        while ph - prev > std::f64::consts::PI {
            ph -= 2.0 * std::f64::consts::PI;
        }
        while ph - prev < -std::f64::consts::PI {
            ph += 2.0 * std::f64::consts::PI;
        }
        prev = ph;
        gains.push((centre, mag, ph));
    }
    if gains.is_empty() {
        return;
    }
    let w = 2.0 * std::f64::consts::PI * f0 / FS;
    let mut k = 0;
    for (n, &(cr, ci)) in c.iter().enumerate() {
        let i = at + n as i64;
        if i < 0 || i as usize >= x.len() {
            continue;
        }
        let t = n as f64;
        while k + 1 < gains.len() && gains[k + 1].0 <= t {
            k += 1;
        }
        let (mag, ph) = if k + 1 < gains.len() && t >= gains[k].0 {
            let u = (t - gains[k].0) / (gains[k + 1].0 - gains[k].0);
            (
                gains[k].1 + u * (gains[k + 1].1 - gains[k].1),
                gains[k].2 + u * (gains[k + 1].2 - gains[k].2),
            )
        } else {
            (gains[k].1, gains[k].2)
        };
        // Re(g * c * e^{j w i}) with g = mag * e^{j ph}
        let (cr, ci) = (cr as f64, ci as f64);
        let a = w * i as f64 + ph;
        let (s, co) = a.sin_cos();
        x[i as usize] -= (mag * (cr * co - ci * s)) as f32;
    }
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
            baseband: |_| (vec![], 0),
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
