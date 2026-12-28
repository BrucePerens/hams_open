// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT4 encoder: a message to the 206 channel tones and the tones to audio (docs/references/JT4_SPEC.md). Own implementation written from
//! that spec; WSJT-X's code is read for the spec and used only as a test oracle (`tools/jt4_oracle`), never copied. Transmit is library
//! code only. The decoder is a separate step.

use crate::jt65::pack_symbols;
use crate::jt_code::encode_bits;
use std::f64::consts::TAU;

/// Channel symbols in one transmission.
pub const CHANNEL_SYMBOLS: usize = 206;
/// Symbol rate in baud.
pub const BAUD: f64 = 4.375;

/// The sync vector; symbol `i` (0-based) uses `SYNC[i + 1]`, the first value is not sent.
pub const SYNC: [u8; 207] = [
    0, 0, 0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 0, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1,
    0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 1, 1, 1, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0,
    1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 0, 1, 0,
    1, 1, 0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 0, 1, 1, 0, 0, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 0,
    1, 0, 0, 0, 1, 1, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1, 0,
    0, 0, 1, 0, 1, 1, 0, 1, 1, 1, 1, 0, 1, 0, 1,
];

/// The 206 tones for 12 message symbols: twice the interleaved code bit plus the sync bit (inverted when `inverted`).
// [@ANCHOR: jt4_channel_tones]
pub fn channel_tones(message: &[u8; 12], inverted: bool) -> [u8; 206] {
    let bits = encode_bits(message);
    let mut tones = [0u8; 206];
    for (i, t) in tones.iter_mut().enumerate() {
        let s = SYNC[i + 1] ^ u8::from(inverted);
        *t = 2 * bits[i] + s;
    }
    tones
}

/// The 206 tones of a message text. The sync is inverted when the message has a `-` at position 9 or later followed by 0, 1, 2 or 3.
// [@ANCHOR: jt4_encode_message]
pub fn encode_message(message: &str) -> Result<[u8; 206], String> {
    let symbols = pack_symbols(message)?;
    let text = message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase();
    let inverted = text.find('-').is_some_and(|i| {
        i + 1 >= 9
            && text
                .as_bytes()
                .get(i + 1)
                .is_some_and(|c| (b'0'..=b'3').contains(c))
    });
    Ok(channel_tones(&symbols, inverted))
}

/// The audio of the tones: constant-amplitude (1.0) phase-continuous tones at `f0 + tone * 4.375 * m` Hz, 12000/4.375 samples per
/// symbol; `m` is 1, 2, 4, 9, 18, 36, 72 for sub-modes A to G.
// [@ANCHOR: jt4_waveform]
pub fn waveform(tones: &[u8; 206], f0: f64, m: f64) -> Vec<f32> {
    let sps = 12000.0 / BAUD;
    let total = (206.0 * sps).round() as usize;
    let mut out = Vec::with_capacity(total);
    let mut phase = 0.0f64;
    for n in 0..total {
        let sym = ((n as f64 / sps) as usize).min(205);
        let f = f0 + f64::from(tones[sym]) * BAUD * m;
        out.push(phase.sin() as f32);
        phase = (phase + TAU * f / 12000.0) % TAU;
    }
    out
}
