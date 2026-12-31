// SPDX-License-Identifier: CC0-1.0
//! Test signals: the SuperFox waveform, a two path fading channel and white noise, reproducible from a seed.
//!
//! Signal to noise ratio is mean signal power over noise power in 2500 Hz, the WSJT-X convention.

use crate::rx::{RATE, SPS};
use crate::TX_SYMBOLS;
use std::f64::consts::{PI, TAU};

/// Samples in a 15 s period.
pub const PERIOD: usize = 180_000;

// [@ANCHOR: superfox_qpc_rng]
/// SplitMix64 (public domain, Steele, Lea and Flood / S. Vigna).
pub struct Rng(pub u64);

impl Rng {
    // [@ANCHOR: superfox_qpc_rng_next]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    // [@ANCHOR: superfox_qpc_rng_uniform]
    /// Uniform in (0, 1].
    pub fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) + 1) as f64 / (1u64 << 53) as f64
    }
    // [@ANCHOR: superfox_qpc_rng_gauss]
    /// Standard normal (Box-Muller).
    pub fn gauss(&mut self) -> f64 {
        (-2.0 * self.uniform().ln()).sqrt() * (TAU * self.uniform()).cos()
    }
}

// [@ANCHOR: superfox_qpc_fading]
/// A two path channel: equal mean power, independent Rayleigh fading with a Gaussian Doppler spectrum.
#[derive(Clone, Copy, Debug)]
pub struct Fading {
    /// Delay of the second path, seconds.
    pub delay: f64,
    /// Doppler spread (twice the standard deviation), Hz.
    pub spread: f64,
}

// [@ANCHOR: superfox_qpc_path]
/// One path's gain over time, as a sum of sinusoids with normally distributed frequencies.
struct Path {
    parts: Vec<(f64, f64)>,
}

impl Path {
    // [@ANCHOR: superfox_qpc_path_new]
    fn new(rng: &mut Rng, spread: f64) -> Path {
        Path {
            parts: (0..64)
                .map(|_| (rng.gauss() * spread / 2.0, rng.uniform() * TAU))
                .collect(),
        }
    }
    // [@ANCHOR: superfox_qpc_path_gain]
    fn gain(&self, t: f64) -> (f64, f64) {
        let norm = 1.0 / (2.0 * self.parts.len() as f64).sqrt();
        self.parts.iter().fold((0.0, 0.0), |(re, im), &(f, p)| {
            let (s, c) = (TAU * f * t + p).sin_cos();
            (re + c * norm, im + s * norm)
        })
    }
}

// [@ANCHOR: superfox_qpc_erf]
fn erf(x: f64) -> f64 {
    // Abramowitz and Stegun 7.1.26
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - ((((1.061_405_429 * t - 1.453_152_027) * t + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-x * x).exp();
    y.copysign(x)
}

// [@ANCHOR: superfox_qpc_phases]
/// Phase of a Gaussian FSK signal (modulation index 1, bandwidth time product `bt`) at every sample, tone 0 at
/// `f0` and moving `drift` Hz from the first sample to the last.
fn phases(tones: &[u8], sps: usize, bt: f64, f0: f64, drift: f64) -> Vec<f64> {
    let k = PI * (2.0 / 2f64.ln()).sqrt() * bt;
    let baud = f64::from(RATE) / sps as f64;
    let len = tones.len() * sps;
    let mut phase = 0.0;
    (0..len)
        .map(|i| {
            let x = i as f64 / sps as f64; // in symbols
            let n = x as isize;
            let tone: f64 = (n - 1..=n + 1)
                .map(|m| {
                    let v = f64::from(tones[m.clamp(0, tones.len() as isize - 1) as usize]);
                    let d = x - m as f64 - 0.5;
                    v * 0.5 * (erf(k * (d + 0.5)) - erf(k * (d - 0.5)))
                })
                .sum();
            let now = phase;
            let f = f0 + drift * (i as f64 / len as f64 - 0.5);
            phase = (phase + TAU * (f + baud * tone) / f64::from(RATE)) % TAU;
            now
        })
        .collect()
}

// [@ANCHOR: superfox_qpc_envelope]
/// Raised cosine ramps of 1/8 symbol at both ends of a transmission of `len` samples.
fn envelope(i: usize, len: usize, sps: usize) -> f64 {
    let ramp = sps / 8;
    let edge = i.min(len - 1 - i);
    if edge < ramp {
        0.5 * (1.0 - (PI * edge as f64 / ramp as f64).cos())
    } else {
        1.0
    }
}

// [@ANCHOR: superfox_qpc_amplitude]
/// Sine amplitude, in units of the noise's standard deviation, of a signal `snr_db` above the noise in 2500 Hz.
fn amplitude(snr_db: f64) -> f64 {
    (2.0 * 10f64.powf(snr_db / 10.0) * 2500.0 / (f64::from(RATE) / 2.0)).sqrt()
}

// [@ANCHOR: superfox_qpc_extra]
/// Impairments of the wanted transmission beyond the channel.
#[derive(Clone, Copy, Debug)]
pub struct Extra {
    /// Frequency change over the transmission, Hz (linear, centred on `f0`).
    pub drift: f64,
    /// Symbols during which nothing is sent.
    pub mute: [bool; TX_SYMBOLS],
}

impl Default for Extra {
    // [@ANCHOR: superfox_qpc_extra_default]
    fn default() -> Self {
        Extra {
            drift: 0.0,
            mute: [false; TX_SYMBOLS],
        }
    }
}

// [@ANCHOR: superfox_qpc_period]
/// One period of audio: the tones (or nothing) starting `0.5 + dt` seconds in, faded, in unit variance noise,
/// scaled to 16 bit samples.
pub fn period(
    tones: Option<&[u8; TX_SYMBOLS]>,
    snr_db: f64,
    f0: f64,
    dt: f64,
    fading: Option<Fading>,
    rng: &mut Rng,
) -> Vec<i16> {
    period_with(tones, snr_db, f0, dt, fading, &Extra::default(), rng)
}

// [@ANCHOR: superfox_qpc_period_with]
/// [`period`] with further impairments.
pub fn period_with(
    tones: Option<&[u8; TX_SYMBOLS]>,
    snr_db: f64,
    f0: f64,
    dt: f64,
    fading: Option<Fading>,
    extra: &Extra,
    rng: &mut Rng,
) -> Vec<i16> {
    let mut out = vec![0.0f64; PERIOD];
    if let Some(tones) = tones {
        let amp = amplitude(snr_db);
        let phase = phases(tones, SPS, 8.0, f0, extra.drift);
        let env = |i: usize| {
            if extra.mute[i / SPS] {
                0.0
            } else {
                envelope(i, phase.len(), SPS)
            }
        };
        let start = ((0.5 + dt) * f64::from(RATE)).round() as isize;
        add_signal(&mut out, &phase, env, amp, start, fading, rng);
    }
    out.iter()
        .map(|&v| ((v + rng.gauss()) * 1000.0).clamp(-32768.0, 32767.0) as i16)
        .collect()
}

// [@ANCHOR: superfox_qpc_add_signal]
/// Adds a transmission with these phases to `out`, from sample `start`, through the channel.
fn add_signal(
    out: &mut [f64],
    phase: &[f64],
    env: impl Fn(usize) -> f64,
    amp: f64,
    start: isize,
    fading: Option<Fading>,
    rng: &mut Rng,
) {
    match fading {
        None => {
            let theta = rng.uniform() * TAU;
            for (i, p) in phase.iter().enumerate() {
                let t = start + i as isize;
                if t >= 0 && (t as usize) < out.len() {
                    out[t as usize] += amp * env(i) * (p + theta).cos();
                }
            }
        }
        Some(f) => {
            let lag = (f.delay * f64::from(RATE)).round() as isize;
            for delay in [0, lag] {
                let path = Path::new(rng, f.spread);
                let mut gain = (0.0, 0.0);
                for (i, p) in phase.iter().enumerate() {
                    if i % 120 == 0 {
                        gain = path.gain(i as f64 / f64::from(RATE)); // 10 ms steps
                    }
                    let t = start + delay + i as isize;
                    if t >= 0 && (t as usize) < out.len() {
                        let (s, c) = p.sin_cos();
                        // each path's mean squared gain is one half: total mean power as unfaded
                        out[t as usize] += amp * env(i) * (gain.0 * c - gain.1 * s);
                    }
                }
            }
        }
    }
}

// [@ANCHOR: superfox_qpc_add_ft8]
/// Adds an FT8 transmission with random data (the published waveform: 79 symbols of 1920 samples, 6.25 Hz tone
/// spacing, BT 2, Costas arrays at symbols 0, 36 and 72), lowest tone at `freq` Hz, `snr_db` above the noise in
/// 2500 Hz of audio made by [`period`].
pub fn add_ft8(
    audio: &mut [i16],
    snr_db: f64,
    freq: f64,
    dt: f64,
    fading: Option<Fading>,
    rng: &mut Rng,
) {
    const COSTAS: [u8; 7] = [3, 1, 4, 0, 6, 5, 2];
    const SPS8: usize = 1920;
    let tones: [u8; 79] = std::array::from_fn(|n| match n % 36 {
        k if k < 7 => COSTAS[k],
        _ => (rng.next_u64() & 7) as u8,
    });
    let phase = phases(&tones, SPS8, 2.0, freq, 0.0);
    let mut out = vec![0.0f64; audio.len()];
    let start = ((0.5 + dt) * f64::from(RATE)).round() as isize;
    let env = |i: usize| envelope(i, phase.len(), SPS8);
    add_signal(
        &mut out,
        &phase,
        env,
        1000.0 * amplitude(snr_db),
        start,
        fading,
        rng,
    );
    for (v, x) in audio.iter_mut().zip(&out) {
        *v = (f64::from(*v) + x).clamp(-32768.0, 32767.0) as i16;
    }
}

// [@ANCHOR: superfox_qpc_add_carrier]
/// Adds a steady sine wave of `freq` Hz whose power is `snr_db` relative to the noise in 2500 Hz.
pub fn add_carrier(audio: &mut [i16], snr_db: f64, freq: f64) {
    let amp = 1000.0 * amplitude(snr_db);
    for (i, v) in audio.iter_mut().enumerate() {
        let x = f64::from(*v) + amp * (TAU * freq * i as f64 / f64::from(RATE)).sin();
        *v = x.clamp(-32768.0, 32767.0) as i16;
    }
}

// [@ANCHOR: superfox_qpc_wav]
/// A minimal mono 16 bit 12 kHz WAV file with a 44 byte header.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for (v, n) in [
        (16u32, 4),
        (1, 2),
        (1, 2),
        (12000, 4),
        (24000, 4),
        (2, 2),
        (16, 2),
    ] {
        w.extend_from_slice(&v.to_le_bytes()[..n]);
    }
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    samples
        .iter()
        .for_each(|s| w.extend_from_slice(&s.to_le_bytes()));
    w
}
