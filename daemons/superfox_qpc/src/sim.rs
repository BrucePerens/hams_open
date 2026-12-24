// SPDX-License-Identifier: CC0-1.0
//! Test signals: the SuperFox waveform, a two path fading channel and white noise, reproducible from a seed.
//!
//! Signal to noise ratio is mean signal power over noise power in 2500 Hz, the WSJT-X convention.

use crate::rx::{BAUD, RATE, SPS};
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
/// Phase of the Gaussian FSK signal (BT 8, modulation index 1) at every sample, tone 0 at `f0`.
fn phases(tones: &[u8; TX_SYMBOLS], f0: f64) -> Vec<f64> {
    let k = PI * (2.0 / 2f64.ln()).sqrt() * 8.0;
    let mut phase = 0.0;
    (0..TX_SYMBOLS * SPS)
        .map(|i| {
            let x = i as f64 / SPS as f64; // in symbols
            let n = x as isize;
            let tone: f64 = (n - 1..=n + 1)
                .map(|m| {
                    let v = f64::from(tones[m.clamp(0, TX_SYMBOLS as isize - 1) as usize]);
                    let d = x - m as f64 - 0.5;
                    v * 0.5 * (erf(k * (d + 0.5)) - erf(k * (d - 0.5)))
                })
                .sum();
            let now = phase;
            phase = (phase + TAU * (f0 + f64::from(BAUD) * tone) / f64::from(RATE)) % TAU;
            now
        })
        .collect()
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
    let mut out = vec![0.0f64; PERIOD];
    if let Some(tones) = tones {
        let amp = (2.0 * 10f64.powf(snr_db / 10.0) * 2500.0 / (f64::from(RATE) / 2.0)).sqrt();
        let phase = phases(tones, f0);
        let ramp = SPS / 8;
        let env = |i: usize| {
            let edge = i.min(phase.len() - 1 - i);
            if edge < ramp {
                0.5 * (1.0 - (PI * edge as f64 / ramp as f64).cos())
            } else {
                1.0
            }
        };
        let start = ((0.5 + dt) * f64::from(RATE)).round() as isize;
        match fading {
            None => {
                let theta = rng.uniform() * TAU;
                for (i, p) in phase.iter().enumerate() {
                    let t = start + i as isize;
                    if t >= 0 && (t as usize) < PERIOD {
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
                        if t >= 0 && (t as usize) < PERIOD {
                            let (s, c) = p.sin_cos();
                            // each path's mean squared gain is one half: total mean power as unfaded
                            out[t as usize] += amp * env(i) * (gain.0 * c - gain.1 * s);
                        }
                    }
                }
            }
        }
    }
    out.iter()
        .map(|&v| ((v + rng.gauss()) * 1000.0).clamp(-32768.0, 32767.0) as i16)
        .collect()
}

// [@ANCHOR: superfox_qpc_add_carrier]
/// Adds a steady sine wave of `freq` Hz whose power is `snr_db` relative to the noise in 2500 Hz.
pub fn add_carrier(audio: &mut [i16], snr_db: f64, freq: f64) {
    let amp = 1000.0 * (2.0 * 10f64.powf(snr_db / 10.0) * 2500.0 / (f64::from(RATE) / 2.0)).sqrt();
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
