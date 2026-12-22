// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Yaesu System Fusion frame information channel header (FICH): its 32 data bits, the CRC and the Golay
//! protection. This is our own implementation; the layout was checked against vectors made with the open MMDVM
//! implementation (used as a test oracle only, nothing is copied).
//!
//! The 4 data bytes hold, from the top bit of byte 0: FI (2, frame information: header, communications,
//! terminator, test), CS (2), CM (2, call mode), BN (2, block number), then byte 1: BT (2, block total), FN (3, frame
//! number), FT (3, frame total), then byte 2: bit 6 dev, bits 4..3 MR, bit 2 VoIP, bits 1..0 DT (data type), and byte
//! 3: bits 6..0 DG-ID. A CRC-16 (CCITT polynomial 0x1021, start 0, result inverted, high byte first) follows,
//! making 6 bytes = 48 bits. The 48 bits are cut into four 12-bit groups, each made a Golay (24, 12) word; the four
//! words (96 bits) are what the convolutional code takes.

use crate::golay::{golay24_decode, golay24_encode};

/// The CRC-16 of `data`: CCITT polynomial 0x1021, start value 0, bitwise inverted at the end.
// [@ANCHOR: ham_digital_modes:ysf_crc16]
pub fn ysf_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    !crc
}

/// Why a FICH could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfFichError]
pub enum YsfFichError {
    /// A Golay word had too many bit errors.
    Golay,
    /// The words decoded, but the CRC did not match.
    Crc,
}

/// The 32 data bits of a FICH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
// [@ANCHOR: ham_digital_modes:YsfFich]
pub struct YsfFich {
    pub data: [u8; 4],
}

impl YsfFich {
    fn get(&self, byte: usize, shift: u32, mask: u8) -> u8 {
        (self.data[byte] >> shift) & mask
    }

    fn set(&mut self, byte: usize, shift: u32, mask: u8, value: u8) {
        self.data[byte] = (self.data[byte] & !(mask << shift)) | ((value & mask) << shift);
    }

    pub fn fi(&self) -> u8 {
        self.get(0, 6, 3)
    }
    pub fn cs(&self) -> u8 {
        self.get(0, 4, 3)
    }
    pub fn cm(&self) -> u8 {
        self.get(0, 2, 3)
    }
    pub fn bn(&self) -> u8 {
        self.get(0, 0, 3)
    }
    pub fn bt(&self) -> u8 {
        self.get(1, 6, 3)
    }
    pub fn frame_number(&self) -> u8 {
        self.get(1, 3, 7)
    }
    pub fn frame_total(&self) -> u8 {
        self.get(1, 0, 7)
    }
    pub fn dev(&self) -> bool {
        self.get(2, 6, 1) == 1
    }
    pub fn mr(&self) -> u8 {
        self.get(2, 3, 3)
    }
    pub fn voip(&self) -> bool {
        self.get(2, 2, 1) == 1
    }
    pub fn dt(&self) -> u8 {
        self.get(2, 0, 3)
    }
    pub fn dgid(&self) -> u8 {
        self.get(3, 0, 0x7f)
    }
    pub fn set_fi(&mut self, v: u8) {
        self.set(0, 6, 3, v)
    }
    pub fn set_cs(&mut self, v: u8) {
        self.set(0, 4, 3, v)
    }
    pub fn set_cm(&mut self, v: u8) {
        self.set(0, 2, 3, v)
    }
    pub fn set_bn(&mut self, v: u8) {
        self.set(0, 0, 3, v)
    }
    pub fn set_bt(&mut self, v: u8) {
        self.set(1, 6, 3, v)
    }
    pub fn set_frame_number(&mut self, v: u8) {
        self.set(1, 3, 7, v)
    }
    pub fn set_frame_total(&mut self, v: u8) {
        self.set(1, 0, 7, v)
    }
    pub fn set_dev(&mut self, v: bool) {
        self.set(2, 6, 1, v as u8)
    }
    pub fn set_mr(&mut self, v: u8) {
        self.set(2, 3, 3, v)
    }
    pub fn set_voip(&mut self, v: bool) {
        self.set(2, 2, 1, v as u8)
    }
    pub fn set_dt(&mut self, v: u8) {
        self.set(2, 0, 3, v)
    }
    pub fn set_dgid(&mut self, v: u8) {
        self.set(3, 0, 0x7f, v)
    }

    /// The 96 bits (12 bytes, first bit first) of the four Golay words of the data plus its CRC.
    // [@ANCHOR: ham_digital_modes:ysf_fich_encode_golay]
    pub fn encode_golay(&self) -> [u8; 12] {
        let crc = ysf_crc16(&self.data);
        let b = [
            self.data[0],
            self.data[1],
            self.data[2],
            self.data[3],
            (crc >> 8) as u8,
            crc as u8,
        ];
        let groups = [
            ((b[0] as u16) << 4) | (b[1] as u16 >> 4),
            (((b[1] & 15) as u16) << 8) | b[2] as u16,
            ((b[3] as u16) << 4) | (b[4] as u16 >> 4),
            (((b[4] & 15) as u16) << 8) | b[5] as u16,
        ];
        let mut out = [0u8; 12];
        for (i, group) in groups.iter().enumerate() {
            let word = golay24_encode(*group);
            out[i * 3] = (word >> 16) as u8;
            out[i * 3 + 1] = (word >> 8) as u8;
            out[i * 3 + 2] = word as u8;
        }
        out
    }

    /// Read the 96 bits back: correct each Golay word, then check the CRC.
    // [@ANCHOR: ham_digital_modes:ysf_fich_decode_golay]
    pub fn decode_golay(bits: &[u8; 12]) -> Result<YsfFich, YsfFichError> {
        let mut g = [0u16; 4];
        for (i, slot) in g.iter_mut().enumerate() {
            let word = ((bits[i * 3] as u32) << 16)
                | ((bits[i * 3 + 1] as u32) << 8)
                | bits[i * 3 + 2] as u32;
            *slot = golay24_decode(word).map_err(|_| YsfFichError::Golay)?.0;
        }
        let b = [
            (g[0] >> 4) as u8,
            (((g[0] & 15) << 4) | (g[1] >> 8)) as u8,
            g[1] as u8,
            (g[2] >> 4) as u8,
            (((g[2] & 15) << 4) | (g[3] >> 8)) as u8,
            g[3] as u8,
        ];
        if ysf_crc16(&b[..4]) != ((b[4] as u16) << 8 | b[5] as u16) {
            return Err(YsfFichError::Crc);
        }
        Ok(YsfFich {
            data: [b[0], b[1], b[2], b[3]],
        })
    }
}

/// Number of bits of the FICH on the air: 100 coded pairs.
pub const YSF_FICH_AIR_BITS: usize = 200;

pub(crate) fn bit(bytes: &[u8], i: usize) -> u8 {
    (bytes[i >> 3] >> (7 - (i & 7))) & 1
}

// [@ANCHOR: ham_digital_modes:ysf_put_bit]
pub(crate) fn put_bit(bytes: &mut [u8], i: usize, v: u8) {
    if v != 0 {
        bytes[i >> 3] |= 0x80 >> (i & 7);
    }
}

/// Where coded pair `i` (0..100) goes on the air: the pair takes bits `n` and `n + 1`.
fn interleave(i: usize) -> usize {
    (i / 5) * 2 + (i % 5) * 40
}

/// The two code bits for input bit `d` with the four previous input bits in `state` (bit 0 the latest).
fn conv_out(state: u32, d: u32) -> (u32, u32) {
    let (d1, d2, d3, d4) = (
        state & 1,
        (state >> 1) & 1,
        (state >> 2) & 1,
        (state >> 3) & 1,
    );
    (d ^ d3 ^ d4, d ^ d1 ^ d2 ^ d4)
}

/// The rate 1/2, constraint length 5 convolutional code (g1 = 1 + D^3 + D^4, g2 = 1 + D + D^2 + D^4) shared by the
/// FICH and the header blocks: one code bit pair per input bit, from the all-zero state. `input` has `steps` bits
/// (packed, first bit first), the last four of them the zero tail.
// [@ANCHOR: ham_digital_modes:ysf_conv_encode]
pub(crate) fn ysf_conv_encode(input: &[u8], steps: usize) -> Vec<(u8, u8)> {
    let mut state = 0u32;
    (0..steps)
        .map(|i| {
            let d = bit(input, i) as u32;
            let (g1, g2) = conv_out(state, d);
            state = ((state << 1) | d) & 15;
            (g1 as u8, g2 as u8)
        })
        .collect()
}

/// Hard-decision Viterbi decoder for that code: `pair(i)` gives the received bit pair of step `i`; the path is
/// forced to end in state 0 (the zero tail). Returns one input bit (0 or 1) per step.
// [@ANCHOR: ham_digital_modes:ysf_viterbi_decode]
pub(crate) fn ysf_viterbi_decode(steps: usize, pair: impl Fn(usize) -> (u8, u8)) -> Vec<u8> {
    const INF: u32 = u32::MAX / 2;
    let mut metric = [INF; 16];
    metric[0] = 0;
    // For each step and new state, the old state the best path came from.
    let mut from = vec![[0u8; 16]; steps];
    for (i, step) in from.iter_mut().enumerate() {
        let (r1, r2) = pair(i);
        let (r1, r2) = (r1 as u32, r2 as u32);
        let mut next = [INF; 16];
        for old in 0..16u32 {
            if metric[old as usize] >= INF {
                continue;
            }
            for d in 0..2u32 {
                let (g1, g2) = conv_out(old, d);
                let cost = metric[old as usize] + (g1 ^ r1) + (g2 ^ r2);
                let new = (((old << 1) | d) & 15) as usize;
                if cost < next[new] {
                    next[new] = cost;
                    step[new] = old as u8;
                }
            }
        }
        metric = next;
    }
    let mut bits = vec![0u8; steps];
    let mut state = 0usize;
    for i in (0..steps).rev() {
        bits[i] = (state & 1) as u8;
        state = from[i][state] as usize;
    }
    bits
}

impl YsfFich {
    /// The 200 bits the FICH occupies on the air (25 bytes, first bit first): the 96 Golay bits and 4 zero bits
    /// through the convolutional code, then interleaved as a 5 by 40 block.
    // [@ANCHOR: ham_digital_modes:ysf_fich_encode_air]
    pub fn encode_air(&self) -> [u8; 25] {
        let golay = self.encode_golay();
        let mut input = [0u8; 13];
        input[..12].copy_from_slice(&golay);
        let mut out = [0u8; 25];
        for (i, (g1, g2)) in ysf_conv_encode(&input, 100).into_iter().enumerate() {
            let n = interleave(i);
            put_bit(&mut out, n, g1);
            put_bit(&mut out, n + 1, g2);
        }
        out
    }

    /// Read the 200 air bits: undo the interleave, correct bit errors with the Viterbi decoder, then decode the
    /// Golay words and check the CRC.
    // [@ANCHOR: ham_digital_modes:ysf_fich_decode_air]
    pub fn decode_air(air: &[u8; 25]) -> Result<YsfFich, YsfFichError> {
        let bits = ysf_viterbi_decode(100, |i| {
            let n = interleave(i);
            (bit(air, n), bit(air, n + 1))
        });
        let mut golay = [0u8; 12];
        for (i, &b) in bits[..96].iter().enumerate() {
            put_bit(&mut golay, i, b);
        }
        YsfFich::decode_golay(&golay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Golay-stage bytes made by the open MMDVM implementation (test oracle) for these data bytes.
    const VECTORS: [([u8; 4], u16, [u8; 12]); 4] = [
        (
            [0; 4],
            0xffff,
            [0, 0, 0, 0, 0, 0, 0, 0xf6, 0x84, 0xff, 0xff, 0xff],
        ),
        (
            [0x12, 0x34, 0x56, 0x78],
            0x4bd3,
            [
                0x12, 0x30, 0xac, 0x45, 0x6b, 0x6c, 0x78, 0x47, 0xaa, 0xbd, 0x38, 0x58,
            ],
        ),
        (
            [0xff; 4],
            0x6630,
            [
                0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x6a, 0xd2, 0x63, 0x0c, 0xf9,
            ],
        ),
        (
            [0x40, 0x2c, 0x01, 0x05],
            0x0150,
            [
                0x40, 0x2f, 0x05, 0xc0, 0x12, 0xa5, 0x05, 0x0e, 0xfe, 0x15, 0x09, 0x4a,
            ],
        ),
    ];

    // Tests [@ANCHOR: ham_digital_modes:ysf_crc16]
    #[test]
    fn crc_matches_the_oracle() {
        for (data, crc, _) in VECTORS {
            assert_eq!(ysf_crc16(&data), crc);
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_fich_encode_golay]
    // Tests [@ANCHOR: ham_digital_modes:YsfFich]
    #[test]
    fn golay_stage_matches_the_oracle() {
        for (data, _, golay) in VECTORS {
            assert_eq!(YsfFich { data }.encode_golay(), golay);
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_fich_decode_golay]
    #[test]
    fn decode_round_trips_and_corrects_three_errors_per_word() {
        for (data, _, golay) in VECTORS {
            assert_eq!(YsfFich::decode_golay(&golay), Ok(YsfFich { data }));
            let mut bad = golay;
            for word in 0..4 {
                bad[word * 3] ^= 0x81;
                bad[word * 3 + 2] ^= 0x04;
            }
            assert_eq!(YsfFich::decode_golay(&bad), Ok(YsfFich { data }));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfFichError]
    #[test]
    fn four_errors_in_a_word_fail_golay_and_a_wrong_crc_fails_crc() {
        let mut bad = VECTORS[1].2;
        bad[0] ^= 0xf0;
        assert_eq!(YsfFich::decode_golay(&bad), Err(YsfFichError::Golay));
        // A valid Golay word set whose CRC bytes belong to different data.
        let other = YsfFich { data: [1, 2, 3, 4] }.encode_golay();
        let mut mixed = VECTORS[1].2;
        mixed[6..].copy_from_slice(&other[6..]);
        assert_eq!(YsfFich::decode_golay(&mixed), Err(YsfFichError::Crc));
    }

    #[test]
    fn fields_read_and_write_their_bits() {
        let mut f = YsfFich::default();
        f.set_fi(2);
        f.set_cs(1);
        f.set_cm(3);
        f.set_bn(1);
        f.set_bt(2);
        f.set_frame_number(5);
        f.set_frame_total(6);
        f.set_dev(true);
        f.set_mr(2);
        f.set_voip(true);
        f.set_dt(1);
        f.set_dgid(0x55);
        assert_eq!(f.data, [0b10_01_11_01, 0b10_101_110, 0b0_1_0_10_1_01, 0x55]);
        assert_eq!((f.fi(), f.cs(), f.cm(), f.bn(), f.bt()), (2, 1, 3, 1, 2));
        assert_eq!(
            (f.frame_number(), f.frame_total(), f.mr(), f.dt(), f.dgid()),
            (5, 6, 2, 1, 0x55)
        );
        assert!(f.dev() && f.voip());
    }

    // Frame bytes after the 5 sync bytes, made by the oracle for the same data as VECTORS.
    const AIR: [&str; 4] = [
        "00000045aa000003e6a9000002e6a8000003f6a90000013eab",
        "1347f994251b183f3c8b21dcf78550dee5d5dd7c67400177fc",
        "eaaaaa042eaaaaa93bc6eaaaab45796aaaabc4e6aaaaab66d3",
        "3d039afbdfc5e1ef859a484162d2964191fea7eb8332a7ede8",
    ];

    fn unhex(s: &str) -> [u8; 25] {
        let mut out = [0u8; 25];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_fich_encode_air]
    // Tests [@ANCHOR: ham_digital_modes:ysf_conv_encode]
    // Tests [@ANCHOR: ham_digital_modes:ysf_put_bit]
    #[test]
    fn air_bits_match_the_oracle() {
        for ((data, _, _), air) in VECTORS.iter().zip(AIR) {
            assert_eq!(YsfFich { data: *data }.encode_air(), unhex(air));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_fich_decode_air]
    // Tests [@ANCHOR: ham_digital_modes:ysf_viterbi_decode]
    #[test]
    fn air_bits_decode_clean_and_with_scattered_bit_errors() {
        for (data, _, _) in VECTORS {
            let fich = YsfFich { data };
            let air = fich.encode_air();
            assert_eq!(YsfFich::decode_air(&air), Ok(fich));
            // Every single error, and a spread of 8 errors well apart.
            for n in 0..YSF_FICH_AIR_BITS {
                let mut bad = air;
                bad[n / 8] ^= 0x80 >> (n % 8);
                assert_eq!(YsfFich::decode_air(&bad), Ok(fich), "bit {n}");
            }
            let mut bad = air;
            for n in [3usize, 29, 55, 81, 107, 133, 159, 185] {
                bad[n / 8] ^= 0x80 >> (n % 8);
            }
            assert_eq!(YsfFich::decode_air(&bad), Ok(fich));
        }
    }

    #[test]
    fn noise_is_rejected() {
        let mut air = [0u8; 25];
        let mut x = 0x1234_5678u32;
        for b in air.iter_mut() {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (x >> 24) as u8;
        }
        assert!(YsfFich::decode_air(&air).is_err());
    }
}
