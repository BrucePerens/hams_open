// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8/FT4 shared codec, our own implementation: the 77-bit message, CRC-14 and LDPC(174,91).
//! Protocol facts: docs/references/FTX_CODEC_SPEC.md. WSJT-X and ft8_lib are used only as test
//! oracles (tools/ftx_oracle), never by this module.

pub mod crc;
pub mod fox;
pub mod ft4;
pub mod ft4_rx;
pub mod ft8_rx;
pub mod hash;
pub mod hound;
pub mod ldpc;
pub mod message;
pub mod rx;
mod sections;
pub mod superfox_msg;
mod tables;

pub use message::{pack77, unpack77};

/// FT8 Costas sync tones, sent three times per transmission (symbols 0-6, 36-42, 72-78).
pub const FT8_COSTAS: [u8; 7] = [3, 1, 4, 0, 6, 5, 2];
/// Gray map from three codeword bits to an FT8 tone.
pub(crate) const FT8_GRAY: [u8; 8] = [0, 1, 3, 2, 5, 6, 4, 7];

/// The 79 FT8 channel tones for message text, or `None` if the text cannot be packed.
// [@ANCHOR: ftx_ft8_tones]
pub fn ft8_tones(text: &str) -> Option<[u8; 79]> {
    Some(ft8_tones_from_bits(&pack77(text)?))
}

/// The 79 FT8 channel tones for 77 message bits.
// [@ANCHOR: ftx_ft8_tones_from_bits]
pub fn ft8_tones_from_bits(msg: &[u8; 77]) -> [u8; 79] {
    let cw = ldpc::encode174(msg);
    let mut t = [0u8; 79];
    t[..7].copy_from_slice(&FT8_COSTAS);
    t[36..43].copy_from_slice(&FT8_COSTAS);
    t[72..79].copy_from_slice(&FT8_COSTAS);
    for i in 0..58 {
        let v = (cw[3 * i] << 2) | (cw[3 * i + 1] << 1) | cw[3 * i + 2];
        t[7 + i + if i >= 29 { 7 } else { 0 }] = FT8_GRAY[v as usize];
    }
    t
}
