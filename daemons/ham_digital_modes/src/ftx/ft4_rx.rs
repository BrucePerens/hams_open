// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT4 receive: the shared engine (`rx.rs`) with FT4's frame parameters (docs/references/FT4_SPEC.md).

use super::ft4::{self, scramble, NN, NSPS, SAMPLE_RATE};
use super::hash::Hashes;
use super::message::unpack77_with;
use super::rx::{self, Mode};

const MODE: Mode = Mode {
    nsps: NSPS,
    nn: NN,
    ntones: 4,
    sync: &[
        (0, &[0, 1, 3, 2]),
        (33, &[1, 0, 2, 3]),
        (66, &[2, 3, 1, 0]),
        (99, &[3, 2, 0, 1]),
    ],
    gray: &[0, 1, 3, 2],
    bin_div: 4,
    sync_min: 0.33,
    sup_bins: 6,
    max_cands: 40,
    osd: Some((0.5, 0.06)),
    baseband,
};

/// Baseband of the FT4 signal for decoded bits (symbol 0 starts one symbol time in).
fn baseband(bits: &[u8; 77]) -> (rx::Baseband, usize) {
    (ft4::baseband(&ft4::tones_from_bits(&scramble(bits))), NSPS)
}

/// Nominal start of the first symbol in a slot, seconds.
const T_START: f64 = 0.5;

// [@ANCHOR: ham_digital_modes_ft4_decoded]
/// One decoded FT4 message.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub text: String,
    /// Frequency of tone 0, Hz.
    pub freq: f64,
    /// Start of the first symbol relative to the nominal 0.5 s, seconds.
    pub dt: f64,
    /// Sync quality: fraction of sync-symbol power on the expected tones (0.25 is noise).
    pub sync: f32,
    /// Signal-to-noise estimate in a 2500 Hz bandwidth, dB.
    pub snr_db: f64,
}

/// Decode every FT4 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz,
/// with no hashed calls known beforehand.
// [@ANCHOR: ftx_ft4_decode]
pub fn decode(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<Decoded> {
    decode_with(x, f_lo, f_hi, &mut Hashes::default())
}

/// Like `decode`, resolving hashed calls through `hashes` and adding every call the slot reveals.
// [@ANCHOR: ftx_ft4_decode_with]
pub fn decode_with(x: &[f32], f_lo: f64, f_hi: f64, hashes: &mut Hashes) -> Vec<Decoded> {
    rx::decode(&MODE, x, f_lo, f_hi, &mut |bits| {
        unpack77_with(&scramble(bits), hashes)
    })
    .into_iter()
    .map(|f| Decoded {
        text: f.text,
        freq: f.freq,
        dt: f.start as f64 / SAMPLE_RATE as f64 - T_START,
        sync: f.sync,
        snr_db: f.snr_db,
    })
    .collect()
}
