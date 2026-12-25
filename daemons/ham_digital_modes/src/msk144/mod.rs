// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 (meteor scatter), our own implementation: the 77-bit message (shared with FT8, see
//! `ftx`), CRC-13, LDPC(128,90), the 144-bit frame, its channel tones and audio. Transmit side is
//! library code only: nothing here keys a radio. Protocol facts: docs/references/MSK144_SPEC.md.
//! WSJT-X is used only as a test oracle (tools/msk144_oracle), never by this module.

pub mod ldpc;
pub mod msk40;
pub mod rx;
mod tables;

use crate::ftx::pack77;

/// Sample rate of the audio, samples per channel tone, and tones (bits) per 72 ms frame.
pub const SAMPLE_RATE: usize = 12_000;
pub const SAMPLES_PER_TONE: usize = 6;
pub const FRAME_TONES: usize = 144;
pub const FRAME_SAMPLES: usize = FRAME_TONES * SAMPLES_PER_TONE;

/// The 8-bit sync word sent at the start of the frame and again after the first 48 codeword bits.
pub const SYNC_WORD: [u8; 8] = [0, 1, 1, 1, 0, 0, 1, 0];

/// The 144 frame bits for a 128-bit codeword: sync word, codeword bits 0-47, sync word, bits 48-127.
// [@ANCHOR: msk144_frame_bits]
pub fn frame_bits(cw: &[u8; 128]) -> [u8; FRAME_TONES] {
    let mut f = [0u8; FRAME_TONES];
    f[..8].copy_from_slice(&SYNC_WORD);
    f[8..56].copy_from_slice(&cw[..48]);
    f[56..64].copy_from_slice(&SYNC_WORD);
    f[64..].copy_from_slice(&cw[48..]);
    f
}

/// The 144 channel tones (0 = low tone, 1 = high tone, a tone at 500 Hz below or above the centre
/// frequency) for 77 message bits. The frame bits alternate between the in-phase and quadrature
/// arms of offset QPSK; the tone is the product rule below, which is the same signal as MSK.
// [@ANCHOR: msk144_tones_from_bits]
pub fn tones_from_bits(msg: &[u8; 77]) -> [u8; FRAME_TONES] {
    let f = frame_bits(&ldpc::encode128(msg));
    let s = |i: usize| if f[i % FRAME_TONES] == 1 { 1i32 } else { -1 };
    let mut t = [0u8; FRAME_TONES];
    for i in 0..FRAME_TONES / 2 {
        // Even tone: do the two bits of this pair agree. Odd tone: do the second bit of the pair
        // and the first bit of the next pair agree (wrapping at the end of the frame).
        let even = (s(2 * i + 1) * s(2 * i) + 1) / 2;
        let odd = (s(2 * i + 1) * s(2 * i + 2) + 1) / 2;
        t[2 * i] = (1 - even) as u8;
        t[2 * i + 1] = odd as u8;
    }
    t
}

/// The 144 channel tones for message text, or `None` if the text cannot be packed.
// [@ANCHOR: msk144_tones]
pub fn tones(text: &str) -> Option<[u8; FRAME_TONES]> {
    Some(tones_from_bits(&pack77(text)?))
}

/// Audio of `frames` consecutive transmissions of the tones: continuous-phase FSK with tones at
/// `centre - 500` and `centre + 500` Hz, 6 samples per tone at 12 kHz, peak amplitude `amp`.
// [@ANCHOR: msk144_modulate]
pub fn modulate(tones: &[u8; FRAME_TONES], centre_hz: f64, amp: f32, frames: usize) -> Vec<f32> {
    modulate_tones(tones, centre_hz, amp, frames)
}

/// The same for a frame of any length (the 40-tone short-message frame).
// [@ANCHOR: msk144_modulate_tones]
pub fn modulate_tones(tones: &[u8], centre_hz: f64, amp: f32, frames: usize) -> Vec<f32> {
    let w = std::f64::consts::TAU / SAMPLE_RATE as f64;
    let mut phi = 0.0f64;
    let mut out = Vec::with_capacity(frames * tones.len() * SAMPLES_PER_TONE);
    for _ in 0..frames {
        for &t in tones.iter() {
            let dphi = w * (centre_hz + if t == 1 { 500.0 } else { -500.0 });
            for _ in 0..SAMPLES_PER_TONE {
                out.push(amp * phi.cos() as f32);
                phi = (phi + dphi) % std::f64::consts::TAU;
            }
        }
    }
    out
}
