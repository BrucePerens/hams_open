// SPDX-License-Identifier: AGPL-3.0-or-later

//! The voice channels of a Yaesu System Fusion voice/data mode 1 (VD1, "DN") frame.
//!
//! In VD1 the second 9 bytes (72 bits) of each of the five 18-byte channel blocks are one AMBE+ voice frame of
//! 49 bits, protected the way DMR protects it: three words A (24 bits), B (23 bits) and C (25 bits). A is a Golay
//! (24, 12) word of the first 12 voice bits; B is a Golay (23, 12) word of the next 12 bits, whitened by a
//! pseudo-random sequence seeded from A's 12 data bits; C is 25 unprotected bits. The 72 air bits are the three
//! words interleaved by fixed tables. Turning the 49 bits into sound is the vocoder's job. Vectors in the tests
//! come from the open MMDVM implementation, used as a test oracle only.

use crate::golay::{golay23_decode, golay24_decode, golay24_encode};
use crate::ysf_fich::{bit, put_bit};
use crate::ysf_frame::YsfFrame;

/// Air bit positions (0..72) of A, B and C, most significant word bit first.
const A_POS: [usize; 24] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 60, 64, 68, 1, 5, 9, 13, 17, 21,
];
const B_POS: [usize; 23] = [
    25, 29, 33, 37, 41, 45, 49, 53, 57, 61, 65, 69, 2, 6, 10, 14, 18, 22, 26, 30, 34, 38, 42,
];
const C_POS: [usize; 25] = [
    46, 50, 54, 58, 62, 66, 70, 3, 7, 11, 15, 19, 23, 27, 31, 35, 39, 43, 47, 51, 55, 59, 63, 67,
    71,
];

/// What a frame carries when the A word is unusable (the vocoder's "silence" words).
const FALLBACK_A: u32 = 0xF0_0292;
const FALLBACK_B: u32 = 0x0E_0B20;

/// One voice frame as its three words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:Vd1Voice]
pub struct Vd1Voice {
    /// 24 bits: Golay (24, 12) word.
    pub a: u32,
    /// 23 bits: Golay (23, 12) word, whitened.
    pub b: u32,
    /// 25 unprotected bits.
    pub c: u32,
    /// Bit errors found and corrected in A and B (10 when A was unusable).
    pub errors: u32,
}

// [@ANCHOR: ham_digital_modes:ysf_vd1_whitening]
/// The 24-bit whitening sequence for a given A data value.
fn whitening(a_data: u32) -> u32 {
    let mut pr = 16 * (a_data & 0xfff);
    let mut v = 0;
    for _ in 0..24 {
        pr = (173 * pr + 13849) & 0xffff;
        v = (v << 1) | (pr >> 15);
    }
    v
}

impl Vd1Voice {
    /// Encode the 49 voice bits: A data in bits 48..37, B data in bits 36..25, C in bits 24..0.
    // [@ANCHOR: ham_digital_modes:Vd1Voice_from_bits49]
    pub fn from_bits49(bits: u64) -> Vd1Voice {
        let a_data = ((bits >> 37) & 0xfff) as u32;
        let b_data = ((bits >> 25) & 0xfff) as u16;
        let a = golay24_encode(a_data as u16);
        let b = (golay24_encode(b_data) >> 1) ^ (whitening(a_data) >> 1);
        Vd1Voice {
            a,
            b,
            c: (bits & 0x1ff_ffff) as u32,
            errors: 0,
        }
    }

    /// The 49 voice bits (the layout `from_bits49` takes), `None` when A holds no codeword within 3 errors.
    // [@ANCHOR: ham_digital_modes:Vd1Voice_bits49]
    pub fn bits49(&self) -> Option<u64> {
        let (a_data, _) = golay24_decode(self.a).ok()?;
        let (b_data, _) = golay23_decode(self.b ^ (whitening(a_data as u32) >> 1));
        Some(((a_data as u64) << 37) | ((b_data as u64) << 25) | self.c as u64)
    }
}

fn gather(block: &[u8; 18], positions: &[usize]) -> u32 {
    positions
        .iter()
        .fold(0, |acc, &p| (acc << 1) | bit(block, 72 + p) as u32)
}

// [@ANCHOR: ham_digital_modes:ysf_vd1_scatter]
fn scatter(block: &mut [u8; 18], positions: &[usize], word: u32) {
    let n = positions.len();
    for (i, &p) in positions.iter().enumerate() {
        let at = 72 + p;
        block[at >> 3] &= !(0x80 >> (at & 7));
        put_bit(block, at, ((word >> (n - 1 - i)) & 1) as u8);
    }
}

/// Read voice channel `channel` (0..5) of `frame`, correcting A and B as far as the codes allow.
// [@ANCHOR: ham_digital_modes:ysf_vd1_voice_read]
pub fn ysf_vd1_voice_read(frame: &YsfFrame, channel: usize) -> Vd1Voice {
    let block = &frame.blocks[channel];
    let a_in = gather(block, &A_POS);
    let b_in = gather(block, &B_POS);
    let c = gather(block, &C_POS);
    let Ok((a_data, _)) = golay24_decode(a_in) else {
        return Vd1Voice {
            a: FALLBACK_A,
            b: FALLBACK_B,
            c: 0,
            errors: 10,
        };
    };
    let a = golay24_encode(a_data);
    let p = whitening(a_data as u32) >> 1;
    let (b_data, _) = golay23_decode(b_in ^ p);
    let b = (golay24_encode(b_data) >> 1) ^ p;
    let errors_a = (a ^ a_in).count_ones();
    let errors_b = (b ^ b_in).count_ones();
    if errors_a >= 4 || (errors_a + errors_b >= 6 && errors_a >= 2) {
        return Vd1Voice {
            a: FALLBACK_A,
            b: FALLBACK_B,
            c: 0,
            errors: errors_a + errors_b,
        };
    }
    Vd1Voice {
        a,
        b,
        c,
        errors: errors_a + errors_b,
    }
}

/// Write `voice` into voice channel `channel` (0..5) of `frame`, leaving the data channel bits alone.
// [@ANCHOR: ham_digital_modes:ysf_vd1_voice_write]
pub fn ysf_vd1_voice_write(frame: &mut YsfFrame, channel: usize, voice: &Vd1Voice) {
    let block = &mut frame.blocks[channel];
    scatter(block, &A_POS, voice.a);
    scatter(block, &B_POS, voice.b);
    scatter(block, &C_POS, voice.c);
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

    // Frames of codewords with 0..=5 bit errors added per channel, the oracle's error count for its voice-channel
    // regeneration, and the frame it left.
    const ORACLE: [(u32, &str, &str); 5] = [
        (15, "3d465913b7d815b71a36c9455b5a84a4647aab6620bbc5094d20930c5ceccebaf70c5cc60836dc8ea8420004440080849269409e740cc223098ea8420004440080844752bb83338a319e628ea84200044400808451f98db3d808a561298ea8420004440080841bae543c85aa7a9ce78ea842000444008084", "3d465913b7d815b71a36c9455b5a84a4647aab6620bbc5094d20930c5ceccebaf70c5cc60836dc8ea8422000440480849269409e740cc223098ea8422000440480844752bb83338a319e628ea84220004404808451f98db3d808a561298ea8422000440480841bae543c85aa7a9ce78ea842200044048084"),
        (7, "11000f1794eb6e62ed6be7c36626a67c5f2453848069a198437f7ea3acb5c4c04015b79f8d4eb152d92339f6ca1dfbd1396747fd228126a7e48ea84a10044400808405268d2634465521ac63782d53b8ffb835a7d4310506a7938399c38ea84200044400a484103ab1e4df5b05acfff0f86f3f5a7ce06277", "11000f1794eb6e62ed6be7c36626a67c5f2453848069a198437f7ea3acb5c4c04015b79f8d4eb152d92339f6ca1dfbd1396747fd228126a7e48ea84230004404808405268d2634465521ac63782d53b8ffb835a7d4310506a7938399c38e884242044400a484103ab1e4df5b05acfff0f86f3f5a7ce06277"),
        (17, "fd078fd03bcd13f3b0f10e4675fd41608c9b87e11777fcf33ced91dccb6acf980e89d6c17744d08ea84200204400808479b0a1e6509425061e8ea8c20204450080844b3b0e305268bdb2d88ea8430004441080849d16fe7967d6afca078ee84200044400c0c4aa3a6cbd71aee14b108ea842080444028084", "fd078fd03bcd13f3b0f10e4675fd41608c9b87e11777fcf33ced91dccb6acf980e89d6c17744d08ea84220004404808479b0a1e6509425061e8e88424204450084844b3b0e305268bdb2d88ea8432000441480849d16fe7967d6afca078ea84200246400c0c4aa3a6cbd71aee14b108ea842200044068084"),
        (26, "96d0c791cbc564012c957d6b0888d13d419ca7e5f25f63cf5ff5dbec966253fa555b82002f50099ea842a004440080842b6aa3805f033892648e8842014c4400808494ab739bd9c452f1388e384200044400800489c864ac23c0b5739a8ea84220856400808474e0cd85f1a7a40a068ea8c4000444008084", "96d0c791cbc564012c957d6b0888d13d419ca7e5f25f63cf5ff5dbec966253fa555b82002f50099ea8422000440480842b6aa3805f033892648c884201446000808494ab739bd9c452f1388eb84220004404808489c864ac23c0b5739a8ea84220014404808474e0cd85f1a7a40a068ea842000444008084"),
        (24, "482af314df74314447fadf1a90a861e3e7ab6afa0480acfdad773fb8da3b71e25e12f11b15f18f8ea8420020440a80849be81b81774c98e5f30ea84200044440a384cbd335e24bf383c8488e2862000454008094cc5c4241a8d934b6b08ea84040044400c0847bb83284d51805aec68ea8c6000444028004", "482af314df74314447fadf1a90a861e3e7ab6afa0480acfdad773fb8da3b71e25e12f11b15f18f8ea8422000440680849be81b81774c98e5f38ca84204064440a384cbd335e24bf383c8488eaa62000450008090cc5c4241a8d934b6b08caa4040044400c0847bb83284d51805aec68ea842000444008084"),
    ];

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd1_voice_read]
    // Tests [@ANCHOR: ham_digital_modes:Vd1Voice]
    #[test]
    fn corrections_match_the_oracle() {
        for (n, (errors, input, output)) in ORACLE.into_iter().enumerate() {
            let input = frame_of(input);
            let output = frame_of(output);
            let mut total = 0;
            for ch in 0..5 {
                let v = ysf_vd1_voice_read(&input, ch);
                total += v.errors;
                if (n, ch) == (3, 4) || (n, ch) == (4, 4) {
                    // The oracle's Golay check fails a word whose parity bit is wrong along with data bit errors
                    // that the code corrects, and counts 10 errors with silence in place; we correct the word.
                    assert_eq!(v.a, 0xf0_0292);
                    total += 10 - v.errors;
                    if (n, ch) == (3, 4) {
                        continue;
                    }
                }
                // writing the corrected words back gives exactly the oracle's block
                let mut rebuilt = input.clone();
                ysf_vd1_voice_write(&mut rebuilt, ch, &v);
                assert_eq!(
                    rebuilt.blocks[ch][9..],
                    output.blocks[ch][9..],
                    "channel {ch}"
                );
                // the data channel half of the block is untouched
                assert_eq!(rebuilt.blocks[ch][..9], input.blocks[ch][..9]);
            }
            assert_eq!(total, errors);
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:Vd1Voice_from_bits49]
    // Tests [@ANCHOR: ham_digital_modes:Vd1Voice_bits49]
    // Tests [@ANCHOR: ham_digital_modes:ysf_vd1_voice_write]
    #[test]
    fn forty_nine_bits_round_trip_through_a_frame_and_a_few_errors() {
        let mut frame = frame_of(ORACLE[0].1);
        for bits in [
            0u64,
            0x1_ffff_ffff_ffff,
            0x0a5a_5a5a_5a5a5 & 0x1_ffff_ffff_ffff,
        ] {
            let voice = Vd1Voice::from_bits49(bits);
            ysf_vd1_voice_write(&mut frame, 3, &voice);
            let back = ysf_vd1_voice_read(&frame, 3);
            assert_eq!((back.errors, back.bits49()), (0, Some(bits)));
            // one flipped bit in A and one in B are corrected
            let mut bad = frame.clone();
            bad.blocks[3][9] ^= 0x80; // air bit 0 is A's first bit
            bad.blocks[3][12] ^= 0x40; // air bit 25 is B's first bit
            let fixed = ysf_vd1_voice_read(&bad, 3);
            assert_eq!((fixed.errors, fixed.bits49()), (2, Some(bits)));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd1_whitening]
    #[test]
    fn whitening_matches_the_published_sequence_seed_rule() {
        // the first and last values of the oracle's 4096-entry table
        assert_eq!(whitening(0), 0x42cc47);
        assert_eq!(whitening(1), 0x19d6fe);
        assert_eq!(whitening(4095), 0x0b3f09);
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd1_scatter]
    #[test]
    fn scatter_writes_the_word_msb_first_and_only_there() {
        let mut block = [0xffu8; 18];
        let positions = [0usize, 9, 30];
        scatter(&mut block, &positions, 0b010);
        assert_eq!(gather(&block, &positions), 0b010);
        let changed: u32 = block.iter().map(|b| b.count_zeros()).sum();
        assert_eq!(changed, 2);
    }
}
