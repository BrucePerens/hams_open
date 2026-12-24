// SPDX-License-Identifier: CC0-1.0
//! A receiver front end: find the sync tones, measure the 129 tone energies of every symbol, turn them into
//! probabilities and run the list decoder, trying more until the CRC and an energy test pass.
//!
//! Written from the signal description (tone spacing = baud = 12000/1024 Hz, 151 symbols, sync on tone 0, start
//! nominally 0.5 s into a 15 s period, tone 0 nominally at 750 Hz) and textbook noncoherent FSK detection.
//!
//! # Probability models
//!
//! With `E` a bin's energy divided by the noise energy per bin and `S` the signal's, the likelihood that the bin
//! holds the signal is proportional to `I0(2 sqrt(E S))` for a steady signal and to `exp(E S / (1 + S))` for a
//! Rayleigh fading one.  `S` is either one value for the whole frame, or follows the sync symbols' energy over
//! time (slow fading).  The attempts go through these models.

use crate::decode::{list_decode, Dist};
use crate::{crc, encode, CODE_SYMBOLS, K, Q, SYNC_POSITIONS, TX_SYMBOLS};
use std::cell::OnceCell;

/// Samples per second expected.
pub const RATE: f32 = 12000.0;
/// Samples per symbol.
pub const SPS: usize = 1024;
/// Tone spacing in Hz.
pub const BAUD: f32 = RATE / SPS as f32;

// [@ANCHOR: superfox_qpc_config]
/// What to search, and how hard.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Expected frequency of the sync tone, Hz.
    pub f0: f32,
    /// Search plus or minus this many Hz.
    pub ftol: f32,
    /// Largest list size used.
    pub max_list: usize,
    /// Least mean energy (in noise units) of the decoded word's tones for it to be believed.
    pub min_score: f32,
}

impl Default for Config {
    // [@ANCHOR: superfox_qpc_config_default]
    fn default() -> Self {
        Config {
            f0: 750.0,
            ftol: 10.0,
            max_list: 256,
            min_score: MIN_SCORE,
        }
    }
}

/// Default acceptance threshold; see the README's false decode measurements.
pub const MIN_SCORE: f32 = 3.2;

/// Mean sync tone energy, in noise units, below which only the small lists are tried.
const WEAK_SYNC: f32 = 2.3;

// [@ANCHOR: superfox_qpc_decoded]
/// A decoded frame.
#[derive(Clone, Debug)]
pub struct Decoded {
    pub info: [u8; K],
    pub payload: [u8; crc::PAYLOAD],
    /// Sync tone frequency, Hz.
    pub freq: f32,
    /// Start of symbol 1, seconds after the nominal 0.5 s.
    pub dt: f32,
    /// The energy test's value.
    pub score: f32,
}

// [@ANCHOR: superfox_qpc_fft]
/// In-place radix-2 FFT of a power-of-two length.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f64::consts::TAU / len as f64;
        for k in 0..len / 2 {
            let (s, c) = (ang * k as f64).sin_cos();
            let (wr, wi) = (c as f32, s as f32);
            for start in (0..n).step_by(len) {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len *= 2;
    }
}

// [@ANCHOR: superfox_qpc_spectrum]
/// `audio[start..start + SPS]` mixed down by `freq` (zeros outside the recording), zero padded to `size`.
fn spectrum(audio: &[f32], start: isize, freq: f32, size: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut re, mut im) = (vec![0.0; size], vec![0.0; size]);
    let step = -std::f64::consts::TAU * f64::from(freq) / f64::from(RATE);
    let (ds, dc) = step.sin_cos();
    let (mut s, mut c) = (0.0f64, 1.0f64);
    for i in 0..SPS {
        let t = start + i as isize;
        let v = if t >= 0 && (t as usize) < audio.len() {
            audio[t as usize]
        } else {
            0.0
        };
        re[i] = v * c as f32;
        im[i] = v * s as f32;
        (s, c) = (s * dc + c * ds, c * dc - s * ds);
    }
    fft(&mut re, &mut im);
    (re, im)
}

// [@ANCHOR: superfox_qpc_tone_energy]
/// Energy of one tone over one symbol.
fn tone_energy(audio: &[f32], start: isize, freq: f32) -> f32 {
    let step = -std::f64::consts::TAU * f64::from(freq) / f64::from(RATE);
    let (ds, dc) = step.sin_cos();
    let (mut s, mut c, mut re, mut im) = (0.0f64, 1.0f64, 0.0f64, 0.0f64);
    for i in 0..SPS {
        let t = start + i as isize;
        if t >= 0 && (t as usize) < audio.len() {
            re += f64::from(audio[t as usize]) * c;
            im += f64::from(audio[t as usize]) * s;
        }
        (s, c) = (s * dc + c * ds, c * dc - s * ds);
    }
    (re * re + im * im) as f32
}

// [@ANCHOR: superfox_qpc_frame_energies]
/// [`tone_energy`] for many frequencies at once, in single precision.
fn frame_energies(audio: &[f32], start: isize, freqs: &[f32]) -> Vec<f32> {
    const LANES: usize = 8;
    let mut out = Vec::with_capacity(freqs.len() + LANES);
    for group in freqs.chunks(LANES) {
        let (mut ds, mut dc) = ([0.0f32; LANES], [1.0f32; LANES]);
        for (k, &f) in group.iter().enumerate() {
            let step = -std::f64::consts::TAU * f64::from(f) / f64::from(RATE);
            (ds[k], dc[k]) = (step.sin() as f32, step.cos() as f32);
        }
        let (mut s, mut c) = ([0.0f32; LANES], [1.0f32; LANES]);
        let (mut re, mut im) = ([0.0f32; LANES], [0.0f32; LANES]);
        for i in 0..SPS {
            let t = start + i as isize;
            let v = if t >= 0 && (t as usize) < audio.len() {
                audio[t as usize]
            } else {
                0.0
            };
            for k in 0..LANES {
                re[k] += v * c[k];
                im[k] += v * s[k];
                (s[k], c[k]) = (s[k] * dc[k] + c[k] * ds[k], c[k] * dc[k] - s[k] * ds[k]);
            }
        }
        out.extend((0..group.len()).map(|k| re[k] * re[k] + im[k] * im[k]));
    }
    out
}

// [@ANCHOR: superfox_qpc_sync_score]
fn sync_score(audio: &[f32], start: isize, freq: f32) -> f32 {
    SYNC_POSITIONS
        .iter()
        .map(|&p| tone_energy(audio, start + ((p - 1) * SPS) as isize, freq))
        .sum()
}

// [@ANCHOR: superfox_qpc_candidate]
/// A time and frequency where the sync tones may be.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    /// Sample at which symbol 1 starts.
    pub start: isize,
    pub freq: f32,
    pub sync: f32,
}

// [@ANCHOR: superfox_qpc_find_sync]
/// The best few sync positions, refined, strongest first.
pub fn find_sync(audio: &[f32], cfg: &Config, count: usize) -> Vec<Candidate> {
    const STEP: isize = 128;
    let bin = BAUD / 8.0;
    let bins = (cfg.ftol / bin).ceil() as isize;
    let starts: Vec<isize> = (-(4800 / STEP)..=(24000 / STEP))
        .map(|i| i * STEP)
        .collect();
    let last = starts[starts.len() - 1] + (88 * SPS) as isize;
    let first = starts[0];
    // power of every frame at the few frequencies of interest
    let freqs: Vec<f32> = (-bins..=bins).map(|b| cfg.f0 + b as f32 * bin).collect();
    let frames: Vec<Vec<f32>> = (0..=(last - first) / STEP)
        .map(|i| frame_energies(audio, first + i * STEP, &freqs))
        .collect();

    let mut all: Vec<Candidate> = Vec::new();
    for (i, &start) in starts.iter().enumerate() {
        for (b, df) in (-bins..=bins).enumerate() {
            let sync = SYNC_POSITIONS
                .iter()
                .map(|&p| frames[i + (p - 1) * SPS / STEP as usize][b])
                .sum();
            all.push(Candidate {
                start,
                freq: cfg.f0 + df as f32 * bin,
                sync,
            });
        }
    }
    all.sort_by(|a, b| b.sync.total_cmp(&a.sync));
    let mut peaks: Vec<Candidate> = Vec::new();
    for c in all {
        if peaks
            .iter()
            .all(|p| (p.start - c.start).abs() > 512 || (p.freq - c.freq).abs() > BAUD / 2.0)
        {
            peaks.push(c);
            if peaks.len() == count {
                break;
            }
        }
    }
    for p in &mut peaks {
        for (dt, df) in [(32, 0.5), (8, 0.2)] {
            let base = *p;
            for i in -2..=2isize {
                for j in -2..=2 {
                    let (start, freq) = (base.start + i * dt, base.freq + j as f32 * df);
                    let sync = sync_score(audio, start, freq);
                    if sync > p.sync
                        || (i, j) == (-2, -2)
                            && p.start == base.start
                            && p.freq == base.freq
                            && dt == 32
                    {
                        // the first evaluation replaces the coarse (differently computed) score
                        *p = Candidate { start, freq, sync };
                    }
                }
            }
        }
    }
    peaks.sort_by(|a, b| b.sync.total_cmp(&a.sync));
    peaks
}

// [@ANCHOR: superfox_qpc_energies_struct]
/// Tone energies of the 151 symbols at a candidate, in units of the noise energy per bin.
pub struct Energies {
    /// `e[symbol][tone]`, tone 0 is sync.
    pub e: Vec<[f32; Q + 1]>,
}

// [@ANCHOR: superfox_qpc_energies]
/// A tone whose own noise estimate is this many times the frame's holds a carrier.
const CARRIER: f32 = 1.8;

/// Measures [`Energies`].
pub fn energies(audio: &[f32], start: isize, freq: f32) -> Energies {
    let mut e: Vec<[f32; Q + 1]> = (0..TX_SYMBOLS)
        .map(|n| {
            let (re, im) = spectrum(audio, start + (n * SPS) as isize, freq, SPS);
            std::array::from_fn(|k| re[k] * re[k] + im[k] * im[k])
        })
        .collect();
    // noise bins are exponentially distributed: mean = median / ln 2.  One estimate for the frame.
    let mut all: Vec<f32> = e.iter().flatten().copied().collect();
    let mid = all.len() / 2;
    let noise =
        (*all.select_nth_unstable_by(mid, f32::total_cmp).1 / std::f32::consts::LN_2).max(1e-12);
    e.iter_mut().flatten().for_each(|v| *v /= noise);
    // A tone that is loud in most symbols is a carrier, not SuperFox: scale it down to the noise level.  The median
    // of noise alone over 151 symbols does not reach the threshold, so a clean frame is left exactly as it was.
    for k in 1..=Q {
        let mut column: Vec<f32> = e.iter().map(|row| row[k]).collect();
        let mid = column.len() / 2;
        let level = *column.select_nth_unstable_by(mid, f32::total_cmp).1 / std::f32::consts::LN_2;
        if level > CARRIER {
            e.iter_mut().for_each(|row| row[k] /= level);
        }
    }
    Energies { e }
}

// [@ANCHOR: superfox_qpc_model]
/// How bin energies are turned into probabilities.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Model {
    /// Steady amplitude.
    Steady,
    /// Rayleigh fading independently from symbol to symbol.
    Rayleigh,
    /// Amplitude follows the sync symbols' energies.
    Tracked,
}

// [@ANCHOR: superfox_qpc_ln_i0]
fn ln_i0(z: f32) -> f32 {
    // Abramowitz and Stegun 9.8.1 and 9.8.2
    if z < 3.75 {
        let t = (z / 3.75) * (z / 3.75);
        (1.0 + t
            * (3.515_623
                + t * (3.089_942_4
                    + t * (1.206_749_2 + t * (0.265_973_2 + t * (0.036_076_8 + t * 0.004_581_3))))))
            .ln()
    } else {
        let t = 3.75 / z;
        let p = 0.398_942_3
            + t * (0.013_285_9
                + t * (0.002_253_2
                    + t * (-0.001_575_6
                        + t * (0.009_162_8
                            + t * (-0.020_577_1
                                + t * (0.026_355_4 + t * (-0.016_476_3 + t * 0.003_923_8)))))));
        z - 0.5 * z.ln() + p.ln()
    }
}

// [@ANCHOR: superfox_qpc_channel_probabilities]
/// Per code symbol probabilities of the 128 values.
pub fn channel_probabilities(en: &Energies, model: Model) -> Vec<Dist> {
    let sync: Vec<(f32, f32)> = SYNC_POSITIONS
        .iter()
        .map(|&p| ((p - 1) as f32, en.e[p - 1][0] - 1.0))
        .collect();
    let mean = (sync.iter().map(|s| s.1).sum::<f32>() / sync.len() as f32).max(0.5);
    let mut out = Vec::with_capacity(CODE_SYMBOLS);
    for n in 0..TX_SYMBOLS {
        if SYNC_POSITIONS.contains(&(n + 1)) {
            continue;
        }
        let snr = match model {
            Model::Steady | Model::Rayleigh => mean,
            Model::Tracked => {
                // Gaussian weighted sync energy around this symbol, held towards the frame mean where sync is far
                let (mut num, mut den) = (0.3 * mean, 0.3);
                for &(t, v) in &sync {
                    let w = (-0.5 * ((n as f32 - t) / 6.0).powi(2)).exp();
                    num += w * v;
                    den += w;
                }
                (num / den).max(0.3)
            }
        };
        let logs: Dist = std::array::from_fn(|v| {
            let e = en.e[n][v + 1];
            match model {
                Model::Rayleigh => e * snr / (1.0 + snr),
                Model::Steady => ln_i0(2.0 * (e * snr).sqrt()),
                // half steady, half fading: the estimate is noisy
                Model::Tracked => 0.5 * (ln_i0(2.0 * (e * snr).sqrt()) + e * snr / (1.0 + snr)),
            }
        });
        let max = logs.iter().copied().fold(f32::MIN, f32::max);
        out.push(std::array::from_fn(|v| (logs[v] - max).exp()));
    }
    out
}

// [@ANCHOR: superfox_qpc_score]
/// Mean energy of the tones a word would have sent.  Noise alone gives about 1 for an arbitrary word.
pub fn score(en: &Energies, info: &[u8; K]) -> f32 {
    let x = encode(info);
    let data = (0..TX_SYMBOLS).filter(|n| !SYNC_POSITIONS.contains(&(n + 1)));
    data.zip(&x[1..])
        .map(|(n, &s)| en.e[n][usize::from(s) + 1])
        .sum::<f32>()
        / CODE_SYMBOLS as f32
}

// [@ANCHOR: superfox_qpc_decode_audio]
/// Decodes one period of 12 kHz audio.
pub fn decode_audio(audio: &[f32], cfg: &Config) -> Option<Decoded> {
    let peaks = find_sync(audio, cfg, 3);
    let best = *peaks.first()?;
    let mut places = vec![(best.start, best.freq)];
    for (dt, df) in [(64, 0.0), (-64, 0.0), (0, 0.8), (0, -0.8)] {
        places.push((best.start + dt, best.freq + df));
    }
    places.extend(peaks.iter().skip(1).map(|p| (p.start, p.freq)));
    // Where the sync tones are barely above the noise (noise alone averages about 1.8 at the best of the places
    // searched and stayed below 2.4 in 600 trials) the large lists are not worth their time: they are skipped.
    let sync0 = energies(audio, best.start, best.freq);
    let weak = SYNC_POSITIONS
        .iter()
        .map(|&p| sync0.e[p - 1][0])
        .sum::<f32>()
        / (SYNC_POSITIONS.len() as f32)
        < WEAK_SYNC;
    // a place is measured when it is first tried: most frames decode at the first
    let measured: Vec<OnceCell<Energies>> = places.iter().map(|_| OnceCell::new()).collect();

    const MODELS: [Model; 3] = [Model::Steady, Model::Tracked, Model::Rayleigh];
    // (list size, how many places): cheap and likely first
    for (list, spread) in [(1, 1), (8, 1), (32, places.len()), (cfg.max_list, 5)] {
        if list > cfg.max_list || (weak && list > 8) {
            continue;
        }
        for (&(start, freq), cell) in places.iter().zip(&measured).take(spread) {
            let en = cell.get_or_init(|| energies(audio, start, freq));
            for model in MODELS {
                for word in list_decode(&channel_probabilities(en, model), list) {
                    let Some(payload) = crc::check(&word) else {
                        continue;
                    };
                    let value = score(en, &word);
                    if value >= cfg.min_score {
                        let dt = start as f32 / RATE - 0.5;
                        return Some(Decoded {
                            info: word,
                            payload,
                            freq,
                            dt,
                            score: value,
                        });
                    }
                }
            }
        }
    }
    None
}
