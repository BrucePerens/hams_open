// SPDX-License-Identifier: AGPL-3.0-or-later

//! The callsign data of a Yaesu System Fusion header frame.
//!
//! A header frame (FICH frame information 0) carries two 20-byte blocks of text in its five channel blocks: the first
//! 9 bytes of each channel block hold the first block (destination and source callsign, 10 characters each, space
//! padded), the last 9 bytes the second (downlink and uplink). Each 20-byte block is whitened with a fixed
//! sequence, gets the FICH's CRC-16 appended (22 bytes), is convolutionally coded with four zero tail bits (180 pairs)
//! and interleaved as a 9 by 40 block across the 45 bytes. Vectors in the tests come from the open MMDVM
//! implementation, used as a test oracle only.

use crate::ysf_fich::{bit, put_bit, ysf_conv_encode, ysf_crc16, ysf_viterbi_decode};
use crate::ysf_frame::YsfFrame;

/// The fixed sequence the 20 text bytes are XORed with.
pub(crate) const WHITENING: [u8; 20] = [
    0x93, 0xd7, 0x51, 0x21, 0x9c, 0x2f, 0x6c, 0xd0, 0xef, 0x0f, 0xf8, 0x3d, 0xf1, 0x73, 0x20, 0x94,
    0xed, 0x1e, 0x7c, 0xd8,
];

/// Where coded pair `i` (0..180) goes: it takes bits `n` and `n + 1` of the 360 bits.
fn interleave(i: usize) -> usize {
    (i / 9) * 2 + (i % 9) * 40
}

/// The 45 coded bytes for 20 text bytes.
// [@ANCHOR: ham_digital_modes:ysf_csd_encode]
pub fn ysf_csd_encode(text: &[u8; 20]) -> [u8; 45] {
    let mut input = [0u8; 23];
    for i in 0..20 {
        input[i] = text[i] ^ WHITENING[i];
    }
    let crc = ysf_crc16(&input[..20]);
    input[20] = (crc >> 8) as u8;
    input[21] = crc as u8;
    let mut out = [0u8; 45];
    for (i, (g1, g2)) in ysf_conv_encode(&input, 180).into_iter().enumerate() {
        let n = interleave(i);
        put_bit(&mut out, n, g1);
        put_bit(&mut out, n + 1, g2);
    }
    out
}

/// The 20 text bytes from 45 coded bytes, or `None` when the CRC does not match after error correction.
// [@ANCHOR: ham_digital_modes:ysf_csd_decode]
pub fn ysf_csd_decode(coded: &[u8; 45]) -> Option<[u8; 20]> {
    let bits = ysf_viterbi_decode(180, |i| {
        let n = interleave(i);
        (bit(coded, n), bit(coded, n + 1))
    });
    let mut bytes = [0u8; 22];
    for (i, &b) in bits[..176].iter().enumerate() {
        put_bit(&mut bytes, i, b);
    }
    if ysf_crc16(&bytes[..20]) != ((bytes[20] as u16) << 8 | bytes[21] as u16) {
        return None;
    }
    let mut text = [0u8; 20];
    for i in 0..20 {
        text[i] = bytes[i] ^ WHITENING[i];
    }
    Some(text)
}

// [@ANCHOR: ham_digital_modes_ysf_csd]
/// Which half of the channel blocks: the first text block (destination and source) or the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YsfCsd {
    First,
    Second,
}

impl YsfCsd {
    // [@ANCHOR: ham_digital_modes:ysf_csd_offset]
    fn offset(self) -> usize {
        match self {
            YsfCsd::First => 0,
            YsfCsd::Second => 9,
        }
    }
}

/// Write a header frame's text block `which` into the frame's channel blocks.
// [@ANCHOR: ham_digital_modes:ysf_frame_set_csd]
pub fn ysf_frame_set_csd(frame: &mut YsfFrame, which: YsfCsd, text: &[u8; 20]) {
    let coded = ysf_csd_encode(text);
    for (i, block) in frame.blocks.iter_mut().enumerate() {
        block[which.offset()..which.offset() + 9].copy_from_slice(&coded[i * 9..i * 9 + 9]);
    }
}

/// Read a header frame's text block `which`.
// [@ANCHOR: ham_digital_modes:ysf_frame_csd]
pub fn ysf_frame_csd(frame: &YsfFrame, which: YsfCsd) -> Option<[u8; 20]> {
    let mut coded = [0u8; 45];
    for (i, block) in frame.blocks.iter().enumerate() {
        coded[i * 9..i * 9 + 9].copy_from_slice(&block[which.offset()..which.offset() + 9]);
    }
    ysf_csd_decode(&coded)
}

/// The callsign shown for 10 text bytes: printable ASCII, trailing spaces and NULs removed.
// [@ANCHOR: ham_digital_modes:ysf_callsign_text]
pub fn ysf_callsign_text(bytes: &[u8]) -> String {
    let text: String = bytes
        .iter()
        .map(|&b| {
            if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                ' '
            }
        })
        .collect();
    text.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    // The 90 channel bytes of a header frame the oracle wrote for these four texts (first and second block).
    const ORACLE: [(&str, &str, &str); 2] = [
        (
            "CQCQCQ    N0CALL    ",
            "CQCQCQ    N0CALL    ",
            "dfe35f3c1a9e2f33f4dfe35f3c1a9e2f33f4b3245abfb2933584bab3245abfb2933584baa9ac376f825111abe6a9ac376f825111abe6314f0986d53e499cf4314f0986d53e499cf4137c363dd4559231b3137c363dd4559231b3",
        ),
        (
            "ALLRADIO  W1AW      ",
            "DESTINATIOSRC-REPEAT",
            "f4ca54401fa21a3f48df1ddf0bf08271af20b418828f869b1efd99f223feb3699d205e5e75a1093c83911d8f6a63411ddfb201eb54560cef027125180993b5d5bc4e242d09437c16df5b3638b315890188ed36c4ed67c4cea7d3",
        ),
    ];

    fn oracle_frame(hex: &str) -> YsfFrame {
        let bytes = unhex(hex);
        let mut frame = YsfFrame {
            fich_air: [0; 25],
            blocks: [[0; 18]; 5],
        };
        for (i, block) in frame.blocks.iter_mut().enumerate() {
            block.copy_from_slice(&bytes[i * 18..i * 18 + 18]);
        }
        frame
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_csd_encode]
    // Tests [@ANCHOR: ham_digital_modes:ysf_frame_set_csd]
    // Tests [@ANCHOR: ham_digital_modes:ysf_csd_offset]
    #[test]
    fn header_frames_match_the_oracle() {
        for (first, second, hex) in ORACLE {
            let mut frame = YsfFrame {
                fich_air: [0; 25],
                blocks: [[0; 18]; 5],
            };
            ysf_frame_set_csd(
                &mut frame,
                YsfCsd::First,
                first.as_bytes().try_into().unwrap(),
            );
            ysf_frame_set_csd(
                &mut frame,
                YsfCsd::Second,
                second.as_bytes().try_into().unwrap(),
            );
            assert_eq!(frame, oracle_frame(hex));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_csd_decode]
    // Tests [@ANCHOR: ham_digital_modes:ysf_frame_csd]
    #[test]
    fn oracle_frames_decode_even_with_bit_errors() {
        for (first, second, hex) in ORACLE {
            let mut frame = oracle_frame(hex);
            assert_eq!(
                ysf_frame_csd(&frame, YsfCsd::First).unwrap(),
                first.as_bytes()
            );
            assert_eq!(
                ysf_frame_csd(&frame, YsfCsd::Second).unwrap(),
                second.as_bytes()
            );
            // Scattered single-bit errors in each half.
            for (b, bit_in) in [(0usize, 0x80u8), (1, 0x04), (2, 0x20), (3, 0x01), (4, 0x40)] {
                frame.blocks[b][b + 2] ^= bit_in;
                frame.blocks[b][9 + b + 2] ^= bit_in;
            }
            assert_eq!(
                ysf_frame_csd(&frame, YsfCsd::First).unwrap(),
                first.as_bytes()
            );
            assert_eq!(
                ysf_frame_csd(&frame, YsfCsd::Second).unwrap(),
                second.as_bytes()
            );
        }
    }

    #[test]
    fn noise_has_no_valid_crc() {
        let mut coded = [0u8; 45];
        let mut x = 99u32;
        for b in coded.iter_mut() {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (x >> 24) as u8;
        }
        assert_eq!(ysf_csd_decode(&coded), None);
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_callsign_text]
    #[test]
    fn callsign_text_drops_padding_and_unprintable_bytes() {
        assert_eq!(ysf_callsign_text(b"W1AW      "), "W1AW");
        assert_eq!(ysf_callsign_text(b"N0\x01CALL\0\0\0"), "N0 CALL");
        assert_eq!(ysf_callsign_text(&[b' '; 10]), "");
    }
}
