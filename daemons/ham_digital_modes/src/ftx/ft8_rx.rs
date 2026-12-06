// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8 receive: the shared engine (`rx.rs`) with FT8's frame parameters (docs/references/FT8_RX_SPEC.md).

use super::message::unpack77;
use super::rx::{self, Mode};
use super::{FT8_COSTAS, FT8_GRAY};

const COSTAS: [usize; 7] = [3, 1, 4, 0, 6, 5, 2];
const MODE: Mode = Mode {
    nsps: 1920,
    nn: 79,
    ntones: 8,
    sync: &[(0, &COSTAS), (36, &COSTAS), (72, &COSTAS)],
    gray: &FT8_GRAY,
    bin_div: 2,
    sync_min: 0.2,
    sup_bins: 2,
    max_cands: 150,
};

/// Nominal start of the first symbol in a slot, seconds.
const T_START: f64 = 0.5;

/// One decoded FT8 message.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub text: String,
    /// Frequency of tone 0, Hz.
    pub freq: f64,
    /// Start of the first symbol relative to the nominal 0.5 s, seconds.
    pub dt: f64,
    /// Sync quality: fraction of sync-symbol power on the expected tones (0.125 is noise).
    pub sync: f32,
    /// Signal-to-noise ratio in 2500 Hz, dB.
    pub snr_db: f64,
}

/// Decode every FT8 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz.
// [@ANCHOR: ftx_ft8_decode]
pub fn decode(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<Decoded> {
    debug_assert_eq!(FT8_COSTAS.len(), COSTAS.len());
    rx::decode(&MODE, x, f_lo, f_hi, &|bits| unpack77(bits))
        .into_iter()
        .map(|f| Decoded {
            text: f.text,
            freq: f.freq,
            dt: f.start as f64 / 12_000.0 - T_START,
            sync: f.sync,
            snr_db: f.snr_db,
        })
        .collect()
}
