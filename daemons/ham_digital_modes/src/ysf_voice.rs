// SPDX-License-Identifier: AGPL-3.0-or-later

//! The voice channels of a Yaesu System Fusion voice/data mode 2 (VD2) frame.
//!
//! Each of the five 144-bit channel blocks of a frame holds 40 bits of data channel and a 104-bit voice channel
//! (VCH). The VCH is bit-interleaved (a 4 by 26 block), whitened with the header sequence, and holds 27 bits sent
//! three times each (81 bits, so a single flipped bit per triple is out-voted), then 22 unprotected bits and a
//! padding bit: the 49 bits of one voice frame. This module undoes and redoes that layer; turning the 49 bits into
//! sound is the vocoder's job. Vectors in the tests come from the open MMDVM implementation, used as a test oracle
//! only.

use crate::ysf_fich::{bit, put_bit};
use crate::ysf_frame::YsfFrame;
use crate::ysf_header::WHITENING;

/// One voice channel after deinterleaving and un-whitening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:Vd2Voice]
pub struct Vd2Voice {
    /// The 104 bits (13 bytes, first bit first), with every triple replaced by its majority.
    pub bits: [u8; 13],
    /// How many triples were not unanimous (0..=27).
    pub corrected: u32,
}

impl Vd2Voice {
    /// The 27 protected bits, the first in the top of the 27.
    pub fn protected_bits(&self) -> u32 {
        (0..27).fold(0, |acc, i| (acc << 1) | bit(&self.bits, i * 3) as u32)
    }

    /// The 22 unprotected bits that follow them.
    pub fn raw_bits(&self) -> u32 {
        (81..103).fold(0, |acc, i| (acc << 1) | bit(&self.bits, i) as u32)
    }

    /// Build the 104 bits from 27 protected bits (each sent three times) and 22 raw bits; the padding bit is 0.
    // [@ANCHOR: ham_digital_modes:Vd2Voice_new]
    pub fn new(protected: u32, raw: u32) -> Vd2Voice {
        let mut bits = [0u8; 13];
        for i in 0..27 {
            let b = ((protected >> (26 - i)) & 1) as u8;
            for k in 0..3 {
                put_bit(&mut bits, i * 3 + k, b);
            }
        }
        for i in 0..22 {
            put_bit(&mut bits, 81 + i, ((raw >> (21 - i)) & 1) as u8);
        }
        Vd2Voice { bits, corrected: 0 }
    }
}

/// Where VCH bit `i` (0..104) sits in the block's 104 voice bits.
fn position(i: usize) -> usize {
    i / 26 + 4 * (i % 26)
}

/// Read voice channel `channel` (0..5) of `frame`.
// [@ANCHOR: ham_digital_modes:ysf_vd2_voice_read]
pub fn ysf_vd2_voice_read(frame: &YsfFrame, channel: usize) -> Vd2Voice {
    let block = &frame.blocks[channel];
    let mut bits = [0u8; 13];
    for i in 0..104 {
        put_bit(&mut bits, i, bit(block, 40 + position(i)));
    }
    for (b, w) in bits.iter_mut().zip(WHITENING) {
        *b ^= w;
    }
    let mut corrected = 0;
    for i in (0..81).step_by(3) {
        let votes = bit(&bits, i) + bit(&bits, i + 1) + bit(&bits, i + 2);
        if votes == 1 || votes == 2 {
            corrected += 1;
            let v = (votes == 2) as u8;
            for k in 0..3 {
                bits[(i + k) >> 3] &= !(0x80 >> ((i + k) & 7));
                put_bit(&mut bits, i + k, v);
            }
        }
    }
    Vd2Voice { bits, corrected }
}

/// Write `voice` into voice channel `channel` (0..5) of `frame`, leaving the data channel bits alone.
// [@ANCHOR: ham_digital_modes:ysf_vd2_voice_write]
pub fn ysf_vd2_voice_write(frame: &mut YsfFrame, channel: usize, voice: &Vd2Voice) {
    let mut bits = voice.bits;
    for (b, w) in bits.iter_mut().zip(WHITENING) {
        *b ^= w;
    }
    let block = &mut frame.blocks[channel];
    for i in 0..104 {
        let n = 40 + position(i);
        block[n >> 3] &= !(0x80 >> (n & 7));
        put_bit(block, n, bit(&bits, i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_of(hex: &str) -> YsfFrame {
        let bytes: Vec<u8> = (0..120)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        let mut frame = YsfFrame {
            fich_air: [0; 25],
            blocks: [[0; 18]; 5],
        };
        for (i, block) in frame.blocks.iter_mut().enumerate() {
            block.copy_from_slice(&bytes[30 + i * 18..48 + i * 18]);
        }
        frame
    }

    // Random 120-byte frames, the oracle's error count for its voice-channel correction, and the frame it left.
    const ORACLE: [(u32, &str, &str); 3] = [
        (98, "3de99ced0cdb5c0d11fbf988738c9ac7c76b79da5c7b17bfd55b2dfb1f74741b1d9fc5159bed44975a5083b64f28dfa061ff7c2d40eb967e2c6f2d00b1c2258bbde25f68a3d4807bc9f553e23546f3b7350d4bd3c23582c16a545a34de34adb370448656196277c0dcc63baf9513bed290da0ebf6ffee932", "3de99ced0cdb5c0d11fbf988738c9ac7c76b79da5c7b17bfd55b2dfb1f74741b1d9fc51991ad601d1a5883962b08d38c61ff7c2d407b90f8246b6f08b1e2e3abb5625f68a3d4807b99375762b16ef5b73f454b11c23582c16ad55c36dab6e5b330a484d41d6677c0dcc63b7fdd739ed090f20a1f2f7ee132"),
        (97, "48d9cffcf307e23dfb3decd5a58f5f2f060222c3165d7dfe308d8168890ead3c712ebfbf6e1de9159627d85fa3764457ae4d03c98f99c3884934f4ca0753840f86e86deb01fd3e6eef3f22f12354088a2eaeec6f0fde740483be4a6591dcf99f1b0232f095cfb1bb28a8390de88e5eded3900168d4e9c949", "48d9cffcf307e23dfb3decd5a58f5f2f060222c3165d7dfe308d8168890ead3c712ebff77e15e995d42fde1fa7f62c73ae4d03c98f19b38c6136f4a203d1c4cd86cc6deb01fd3e6eef174673a3d00a0e2e6ea4630fde740483a64c61b99c5db31b0eb29895ebb1bb28a8390ce68eded0d7902968d4cdc38d"),
        (104, "f900fa3c87df6aa4bad97b43426163b6d7681eb96aa9ce2ce2c3766b56184f723ab111d6f9b5089bdd2cc95b5a26ce5d036a677dd650b4138f7999313c70e8de4a6f2e3faed9dac3f723afb75d33baef2c7c3d680b5241f6054bc6796399c82fa0b9850820eebb216a46d8d5044249f242505f0a9da378f8", "f900fa3c87df6aa4bad97b43426163b6d7681eb96aa9ce2ce2c3766b56184f723ab111d55d35e89d5d2ecf5b7a222e55036a677dd659ba538fd919f33878c4d448272e3faed9daf77f438bbf7d3bb82f2e763d620b5241f6050cc4f9211d4c2ba0b5818884eebb216a46d8955c628ff2a2d45f0c91a378be")
    ];

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd2_voice_read]
    // Tests [@ANCHOR: ham_digital_modes:Vd2Voice]
    #[test]
    fn corrections_match_the_oracle() {
        for (errors, input, output) in ORACLE {
            let input = frame_of(input);
            let output = frame_of(output);
            let mut total = 0;
            for ch in 0..5 {
                let v = ysf_vd2_voice_read(&input, ch);
                total += v.corrected;
                // The oracle writes back a corrected channel only when it changed something; either way the
                // corrected voice channel equals what it reads back from its own output.
                assert_eq!(v, {
                    let mut o = ysf_vd2_voice_read(&output, ch);
                    o.corrected = v.corrected;
                    o
                });
            }
            assert_eq!(total, errors);
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd2_voice_write]
    // Tests [@ANCHOR: ham_digital_modes:Vd2Voice_new]
    #[test]
    fn write_then_read_round_trips_and_keeps_the_data_channel() {
        let mut frame = frame_of(ORACLE[0].1);
        let before = frame.clone();
        let voice = Vd2Voice::new(0x5a5_a5a5 & 0x7ff_ffff, 0x2a_5a5a & 0x3f_ffff);
        ysf_vd2_voice_write(&mut frame, 2, &voice);
        let back = ysf_vd2_voice_read(&frame, 2);
        assert_eq!(back, voice);
        assert_eq!(back.protected_bits(), 0x5a5_a5a5 & 0x7ff_ffff);
        assert_eq!(back.raw_bits(), 0x2a_5a5a & 0x3f_ffff);
        // the first 40 bits of the block (data channel) and other blocks are untouched
        assert_eq!(frame.blocks[2][..5], before.blocks[2][..5]);
        assert_eq!(frame.blocks[1], before.blocks[1]);
    }

    #[test]
    fn a_single_flipped_bit_in_a_triple_is_out_voted() {
        let mut frame = frame_of(ORACLE[0].1);
        let voice = Vd2Voice::new(0x123_4567, 0x1_2345);
        ysf_vd2_voice_write(&mut frame, 0, &voice);
        // VCH bit 5 sits at block bit 40 + 20 = 60
        frame.blocks[0][7] ^= 0x08;
        let back = ysf_vd2_voice_read(&frame, 0);
        assert_eq!(back.protected_bits(), 0x123_4567);
        assert_eq!((back.raw_bits(), back.corrected), (0x1_2345, 1));
    }
}
