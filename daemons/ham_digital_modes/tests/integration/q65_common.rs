// SPDX-License-Identifier: AGPL-3.0-or-later
//! Shared helpers of the Q65 receiver tests: a transmission placed in a period of audio, with white noise at a stated SNR.
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::{channel_tones_copied, waveform};

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn gauss(&mut self) -> f64 {
        let (a, b) = (self.next().max(1e-300), self.next());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
}

/// One period of audio (`period_s` seconds at 12 kHz) holding the transmission of `text` with tone 0 at `f0` and its first symbol
/// `start` samples into the period, plus white noise giving `snr_db` in a 2500 Hz bandwidth (None: no noise).
pub fn period_audio(
    text: &str,
    f0: f64,
    submode: char,
    period_s: u32,
    start: usize,
    snr_db: Option<f64>,
    seed: u64,
) -> Vec<f32> {
    period_audio_copied(text, false, f0, submode, period_s, start, snr_db, seed)
}

/// `period_audio` with the Pileup "copied last transmission" bit (the spare 78th bit) set as `copied` says.
#[allow(clippy::too_many_arguments)]
pub fn period_audio_copied(
    text: &str,
    copied: bool,
    f0: f64,
    submode: char,
    period_s: u32,
    start: usize,
    snr_db: Option<f64>,
    seed: u64,
) -> Vec<f32> {
    let tones = channel_tones_copied(&pack77(text).unwrap(), copied);
    let w = waveform(&tones, f0, submode, period_s).unwrap();
    let mut out = vec![0f32; period_s as usize * 12_000];
    for (i, v) in w.iter().enumerate() {
        if start + i < out.len() {
            out[start + i] = *v;
        }
    }
    if let Some(db) = snr_db {
        let sigma = (0.5 * 6000.0 / (2500.0 * 10f64.powf(db / 10.0))).sqrt();
        let mut r = Rng(seed | 1);
        for v in out.iter_mut() {
            *v += (sigma * r.gauss()) as f32;
        }
    }
    out
}
