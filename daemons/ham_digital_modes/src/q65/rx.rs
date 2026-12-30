// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 receiver front end: tone powers per symbol and the synchronisation search (docs/references/Q65_SPEC.md section 7).
//! Own implementation written from that spec.
use super::{
    samples_per_symbol, submode_multiplier, CHANNEL_SYMBOLS, CODEWORD_SYMBOLS, SAMPLE_RATE,
    SYNC_POSITIONS,
};
use rustfft::num_complex::Complex32;

const FS: f64 = SAMPLE_RATE as f64;

// [@ANCHOR: ham_digital_modes_q65_candidate]
/// A place in time and frequency where a Q65 transmission may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    /// Frequency of tone 0 (the sync tone), Hz.
    pub f0_hz: f64,
    /// Sample index of the first symbol (may be a little negative for a signal that starts early).
    pub start: i64,
    /// Sync strength: mean power at the sync tone over the sync symbols divided by the mean over the data symbols, minus one.
    pub sync: f64,
}

fn is_sync(pos0: usize) -> bool {
    SYNC_POSITIONS.contains(&(pos0 + 1))
}

/// Powers of the 65 tones (tone 0 is the sync tone, tones 1 to 64 the data) in each of the 85 symbols, for a transmission whose first
/// symbol starts at sample `start` with tone 0 at `f0_hz`. Each is the squared magnitude of the rectangular-window DFT over one symbol
/// at the tone's exact frequency; samples outside the audio count as zero. `None` for a period or sub-mode that does not exist.
// [@ANCHOR: q65_symbol_powers]
pub fn symbol_powers(
    audio: &[f32],
    start: i64,
    f0_hz: f64,
    submode: char,
    period_s: u32,
) -> Option<Vec<[f32; 65]>> {
    let nsps = samples_per_symbol(period_s)?;
    let mult = f64::from(submode_multiplier(submode)?);
    let step = FS / nsps as f64 * mult;
    let mut cs = vec![0f32; 65 * nsps];
    let mut sn = vec![0f32; 65 * nsps];
    for t in 0..65 {
        let w = std::f64::consts::TAU * (f0_hz + t as f64 * step) / FS;
        for n in 0..nsps {
            let ph = (w * n as f64) % std::f64::consts::TAU;
            cs[t * nsps + n] = ph.cos() as f32;
            sn[t * nsps + n] = ph.sin() as f32;
        }
    }
    let mut out = Vec::with_capacity(CHANNEL_SYMBOLS);
    let mut seg = vec![0f32; nsps];
    for j in 0..CHANNEL_SYMBOLS {
        let s0 = start + (j * nsps) as i64;
        for (n, v) in seg.iter_mut().enumerate() {
            let i = s0 + n as i64;
            *v = if i >= 0 && (i as usize) < audio.len() {
                audio[i as usize]
            } else {
                0.0
            };
        }
        let mut row = [0f32; 65];
        for (t, p) in row.iter_mut().enumerate() {
            let (c, s) = (&cs[t * nsps..(t + 1) * nsps], &sn[t * nsps..(t + 1) * nsps]);
            let (mut re, mut im) = (0f32, 0f32);
            for n in 0..nsps {
                re += seg[n] * c[n];
                im += seg[n] * s[n];
            }
            *p = re * re + im * im;
        }
        out.push(row);
    }
    Some(out)
}

/// Sync strength of tone-0 powers: the mean over the 22 sync symbols over the mean over the 63 data symbols, minus one (data symbols
/// never use tone 0, so the second is the noise level).
// [@ANCHOR: q65_sync_strength]
pub fn sync_strength(tone0: &[f32]) -> f64 {
    let (mut s, mut d) = (0f64, 0f64);
    for (j, &p) in tone0.iter().enumerate().take(CHANNEL_SYMBOLS) {
        if is_sync(j) {
            s += f64::from(p);
        } else {
            d += f64::from(p);
        }
    }
    let n = SYNC_POSITIONS.len() as f64;
    let m = CODEWORD_SYMBOLS as f64;
    if d <= 0.0 {
        return 0.0;
    }
    (s / n) / (d / m) - 1.0
}

/// Tone-0 power in each of the 85 symbols for one hypothesis (the direct DFT, no other tones).
// [@ANCHOR: ham_digital_modes:q65_tone0_powers]
fn tone0_powers(audio: &[f32], start: i64, f0_hz: f64, nsps: usize) -> Vec<f32> {
    let w = std::f64::consts::TAU * f0_hz / FS;
    let tw: Vec<Complex32> = (0..nsps)
        .map(|n| {
            let ph = (w * n as f64) % std::f64::consts::TAU;
            Complex32::new(ph.cos() as f32, ph.sin() as f32)
        })
        .collect();
    (0..CHANNEL_SYMBOLS)
        .map(|j| {
            let s0 = start + (j * nsps) as i64;
            let mut acc = Complex32::new(0.0, 0.0);
            for (n, t) in tw.iter().enumerate() {
                let i = s0 + n as i64;
                if i >= 0 && (i as usize) < audio.len() {
                    acc += *t * audio[i as usize];
                }
            }
            acc.norm_sqr()
        })
        .collect()
}

/// Search the audio for Q65 transmissions: tone 0 between `f_min_hz` and `f_max_hz`, first symbol starting within `dt_max_s` seconds of
/// `nominal_start_s` (the period's nominal audio start, 0.5 s for 15 and 30 s periods, 1 s for longer ones). A coarse pass slides a
/// quarter-symbol grid over a spectrogram with half-baud bins and scores each place with `sync_strength`; the best `max_candidates` local
/// maxima above `min_sync` are refined on a finer grid by direct DFT. Strongest first. Starts before sample 0 are not searched; a
/// transmission running past the end of the audio is (about 2.5 s of EME delay needs `dt_max_s` of 3).
// [@ANCHOR: q65_find_candidates]
#[allow(clippy::too_many_arguments)]
pub fn find_candidates(
    audio: &[f32],
    period_s: u32,
    submode: char,
    f_min_hz: f64,
    f_max_hz: f64,
    nominal_start_s: f64,
    dt_max_s: f64,
    min_sync: f64,
    max_candidates: usize,
) -> Vec<Candidate> {
    let Some(nsps) = samples_per_symbol(period_s) else {
        return Vec::new();
    };
    if submode_multiplier(submode).is_none() || f_max_hz < f_min_hz {
        return Vec::new();
    }
    let baud = FS / nsps as f64;
    let hop = nsps / 4;
    let span = nsps * CHANNEL_SYMBOLS;
    if audio.len() < span / 2 {
        return Vec::new();
    }
    // A late signal (an EME echo path) runs off the end of the recording: search it against silence there.
    let latest = ((nominal_start_s + dt_max_s).max(0.0) * FS) as usize;
    let mut audio = std::borrow::Cow::Borrowed(audio);
    if audio.len() < latest + span {
        audio.to_mut().resize(latest + span, 0.0);
    }
    let audio: &[f32] = &audio;
    // Spectrogram: frame h covers samples h*hop .. h*hop+nsps, bins at f_lo + b*baud/2 (zero padded to 2 nsps).
    let f_lo = (f_min_hz - baud).max(0.0);
    let nbins = ((f_max_hz + baud - f_lo) / (baud / 2.0)).ceil() as usize + 1;
    let nfft = 2 * nsps;
    let nframes = audio.len().saturating_sub(nsps) / hop + 1;
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let w = -std::f64::consts::TAU * f_lo / FS;
    let mixed: Vec<Complex32> = audio
        .iter()
        .enumerate()
        .map(|(n, &v)| {
            let ph = (w * n as f64) % std::f64::consts::TAU;
            Complex32::new(ph.cos() as f32 * v, ph.sin() as f32 * v)
        })
        .collect();
    let mut spec = vec![vec![0f32; nbins]; nframes];
    let mut buf = vec![Complex32::new(0.0, 0.0); nfft];
    for (h, row) in spec.iter_mut().enumerate() {
        buf[..nsps].copy_from_slice(&mixed[h * hop..h * hop + nsps]);
        buf[nsps..].fill(Complex32::new(0.0, 0.0));
        fft.process(&mut buf);
        for (b, v) in row.iter_mut().enumerate() {
            *v = buf[b.min(nfft - 1)].norm_sqr();
        }
    }
    // Score every quarter-symbol start and half-baud bin.
    let nominal = (nominal_start_s * FS) as i64;
    let lo = (nominal - (dt_max_s * FS) as i64).max(0);
    let hi = nominal + (dt_max_s * FS) as i64;
    let k_lo = (lo as usize).div_ceil(hop);
    let k_hi = (hi.max(0) as usize) / hop;
    let b_lo = ((f_min_hz - f_lo) / (baud / 2.0)).floor() as usize;
    let b_hi = (((f_max_hz - f_lo) / (baud / 2.0)).ceil() as usize).min(nbins - 1);
    let mut best: Vec<(f64, usize)> = vec![(f64::MIN, 0); nbins]; // per bin: best score and its start index
    for b in b_lo..=b_hi {
        for k in k_lo..=k_hi {
            if k + 4 * (CHANNEL_SYMBOLS - 1) >= nframes {
                break;
            }
            let t0: Vec<f32> = (0..CHANNEL_SYMBOLS).map(|j| spec[k + 4 * j][b]).collect();
            let sc = sync_strength(&t0);
            if sc > best[b].0 {
                best[b] = (sc, k);
            }
        }
    }
    let mut peaks: Vec<(f64, usize, usize)> = Vec::new();
    for b in b_lo..=b_hi {
        let (sc, k) = best[b];
        if sc < min_sync {
            continue;
        }
        let near = |o: usize| {
            if o >= b_lo && o <= b_hi {
                best[o].0
            } else {
                f64::MIN
            }
        };
        if (b >= 2 && near(b - 2) > sc)
            || (b >= 1 && near(b - 1) > sc)
            || near(b + 1) >= sc
            || near(b + 2) >= sc
        {
            continue;
        }
        peaks.push((sc, b, k));
    }
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    peaks.truncate(max_candidates);
    // Refine each on a finer time and frequency grid.
    let mut out = Vec::new();
    for (_, b, k) in peaks {
        let f_c = f_lo + b as f64 * baud / 2.0;
        let s_c = (k * hop) as i64;
        let mut top = Candidate {
            f0_hz: f_c,
            start: s_c,
            sync: f64::MIN,
        };
        for di in -2i64..=2 {
            for dj in -2i64..=2 {
                let start = s_c + di * (nsps as i64 / 16);
                let f0 = f_c + dj as f64 * baud / 8.0;
                let sc = sync_strength(&tone0_powers(audio, start, f0, nsps));
                if sc > top.sync {
                    top = Candidate {
                        f0_hz: f0,
                        start,
                        sync: sc,
                    };
                }
            }
        }
        out.push(top);
    }
    out.sort_by(|a, b| b.sync.total_cmp(&a.sync));
    out
}

/// Energies of the data tones' neighbourhoods for the fast-fading metric: for each of the 63 data symbols, `64 * (2 + m)` bins
/// (`m` the tone spacing in bauds: 1, 2, 4, 8, 16) spaced one baud apart, the centre of data tone 0 being bin 64, so each tone has 64
/// bins of margin either side and tone `t` is centred on bin `64 + t * m`. A bin's energy is the squared magnitude of the
/// rectangular-window DFT over one symbol at its frequency (one FFT per symbol after shifting tone 0 to zero frequency). `None` for a
/// period or sub-mode that does not exist.
// [@ANCHOR: q65_bin_energies]
pub fn bin_energies(
    audio: &[f32],
    start: i64,
    f0_hz: f64,
    submode: char,
    period_s: u32,
) -> Option<Vec<f32>> {
    let nsps = samples_per_symbol(period_s)?;
    let m = submode_multiplier(submode)? as i64;
    let per_sym = 64 * (2 + m as usize);
    let w = std::f64::consts::TAU * f0_hz / FS;
    let shift: Vec<Complex32> = (0..nsps)
        .map(|n| {
            let ph = (w * n as f64) % std::f64::consts::TAU;
            Complex32::new(ph.cos() as f32, -ph.sin() as f32)
        })
        .collect();
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(nsps);
    let mut out = Vec::with_capacity(CODEWORD_SYMBOLS * per_sym);
    let mut buf = vec![Complex32::new(0.0, 0.0); nsps];
    for j in (0..CHANNEL_SYMBOLS).filter(|&j| !is_sync(j)) {
        let s0 = start + (j * nsps) as i64;
        for (n, v) in buf.iter_mut().enumerate() {
            let i = s0 + n as i64;
            let x = if i >= 0 && (i as usize) < audio.len() {
                audio[i as usize]
            } else {
                0.0
            };
            *v = shift[n] * x;
        }
        fft.process(&mut buf);
        for b in 0..per_sym as i64 {
            let k = (m + b - 64).rem_euclid(nsps as i64) as usize;
            out.push(buf[k].norm_sqr());
        }
    }
    Some(out)
}
