// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT9 encoder: a message to the 85 channel tones and the tones to audio (docs/references/JT9_SPEC.md). Own implementation written from
//! that spec; WSJT-X's code is read for the spec and used only as a test oracle (`tools/jt9_oracle`), never copied. Transmit is library
//! code only. The decoder is a separate step.

use crate::jt65::pack_symbols;
use crate::jt_code::encode_bits;
use std::f64::consts::TAU;

/// Channel symbols in one transmission.
pub const CHANNEL_SYMBOLS: usize = 85;
/// 1-based positions of the sync symbols.
pub const SYNC_POSITIONS: [usize; 16] =
    [1, 2, 5, 10, 16, 23, 33, 35, 51, 52, 55, 60, 66, 73, 83, 85];

/// The 85 tones for 12 message symbols: tone 0 at the 16 sync positions, the 69 Gray coded 3-bit groups of the interleaved code bits
/// (plus one zero bit) as tones 1 to 8 elsewhere.
// [@ANCHOR: jt9_channel_tones]
pub fn channel_tones(message: &[u8; 12]) -> [u8; 85] {
    let bits = encode_bits(message);
    let bit = |i: usize| if i < 206 { bits[i] } else { 0 };
    let mut tones = [0u8; 85];
    let mut k = 0;
    for (i, t) in tones.iter_mut().enumerate() {
        if SYNC_POSITIONS.contains(&(i + 1)) {
            continue;
        }
        let v = (bit(3 * k) << 2) | (bit(3 * k + 1) << 1) | bit(3 * k + 2);
        *t = (v ^ (v >> 1)) + 1;
        k += 1;
    }
    tones
}

/// The 85 tones of a message text.
// [@ANCHOR: jt9_encode_message]
pub fn encode_message(message: &str) -> Result<[u8; 85], String> {
    Ok(channel_tones(&pack_symbols(message)?))
}

/// Samples per symbol at 12 kHz of the fast sub-modes E to H (`k` = 4 to 7): 480, 240, 120, 60.
// [@ANCHOR: jt9_fast_samples_per_symbol]
pub fn fast_samples_per_symbol(k: u32) -> Option<usize> {
    (4..=7).contains(&k).then(|| 60usize << (7 - k))
}

/// The audio of the tones: constant-amplitude (1.0) phase-continuous tones at `f0 + tone * 12000 / nsps` Hz, `nsps` samples per symbol
/// at 12 kHz (6912 for JT9 in a one minute period).
// [@ANCHOR: jt9_waveform]
pub fn waveform(tones: &[u8; 85], f0: f64, nsps: usize) -> Vec<f32> {
    let baud = 12000.0 / nsps as f64;
    let mut out = Vec::with_capacity(85 * nsps);
    let mut phase = 0.0f64;
    for &t in tones {
        let f = f0 + f64::from(t) * baud;
        for _ in 0..nsps {
            out.push(phase.sin() as f32);
            phase = (phase + TAU * f / 12000.0) % TAU;
        }
    }
    out
}
