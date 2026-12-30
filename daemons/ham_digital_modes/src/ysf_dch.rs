// SPDX-License-Identifier: AGPL-3.0-or-later

//! The data channels (DCH) of Yaesu System Fusion communications frames beyond VD mode 1, and the callsign
//! segments they carry.
//!
//! * VD mode 2: each channel block starts with 5 data bytes; the 25 bytes are one coded block of 10 text bytes
//!   (whitened with the header sequence, CRC-16 appended, convolutionally coded to 100 pairs, interleaved 5 by 20).
//! * Data FR mode: the first 9 bytes of each block are one 20-byte text block and the last 9 bytes another; this is
//!   exactly the header frame layout of `ysf_header` (`ysf_frame_csd`). VD mode 1 frames use only the first half
//!   that way, the second half being voice.
//! * Voice FR mode: the first 45 bytes after the FICH are one coded 20-byte block, not whitened.
//!
//! The frame number (FICH FN) says which fields a text block holds. Vectors in the tests come from the open MMDVM
//! implementation, used as a test oracle only.

use crate::ysf_fich::{bit, put_bit, ysf_conv_encode, ysf_crc16, ysf_viterbi_decode, YsfFich};
use crate::ysf_frame::YsfFrame;
use crate::ysf_header::{ysf_callsign_text, ysf_frame_csd, YsfCsd, WHITENING};

/// Where coded pair `i` (0..100) of a VD2 block goes.
fn interleave_5_20(i: usize) -> usize {
    (i / 5) * 2 + (i % 5) * 40
}

// [@ANCHOR: ham_digital_modes:ysf_vd2_encode]
/// The 25 coded bytes for 10 text bytes.
fn vd2_encode(text: &[u8; 10]) -> [u8; 25] {
    let mut input = [0u8; 13];
    for i in 0..10 {
        input[i] = text[i] ^ WHITENING[i];
    }
    let crc = ysf_crc16(&input[..10]);
    input[10] = (crc >> 8) as u8;
    input[11] = crc as u8;
    let mut out = [0u8; 25];
    for (i, (g1, g2)) in ysf_conv_encode(&input, 100).into_iter().enumerate() {
        let n = interleave_5_20(i);
        put_bit(&mut out, n, g1);
        put_bit(&mut out, n + 1, g2);
    }
    out
}

/// Write the VD mode 2 data channel of `frame`.
// [@ANCHOR: ham_digital_modes:ysf_vd2_dch_set]
pub fn ysf_vd2_dch_set(frame: &mut YsfFrame, text: &[u8; 10]) {
    let coded = vd2_encode(text);
    for (i, block) in frame.blocks.iter_mut().enumerate() {
        block[..5].copy_from_slice(&coded[i * 5..i * 5 + 5]);
    }
}

/// Read the VD mode 2 data channel of `frame`; `None` when the CRC fails after error correction.
// [@ANCHOR: ham_digital_modes:ysf_vd2_dch_get]
pub fn ysf_vd2_dch_get(frame: &YsfFrame) -> Option<[u8; 10]> {
    let mut coded = [0u8; 25];
    for (i, block) in frame.blocks.iter().enumerate() {
        coded[i * 5..i * 5 + 5].copy_from_slice(&block[..5]);
    }
    let bits = ysf_viterbi_decode(100, |i| {
        let n = interleave_5_20(i);
        (bit(&coded, n), bit(&coded, n + 1))
    });
    let mut bytes = [0u8; 12];
    for (i, &b) in bits[..96].iter().enumerate() {
        put_bit(&mut bytes, i, b);
    }
    if ysf_crc16(&bytes[..10]) != ((bytes[10] as u16) << 8 | bytes[11] as u16) {
        return None;
    }
    let mut text = [0u8; 10];
    for i in 0..10 {
        text[i] = bytes[i] ^ WHITENING[i];
    }
    Some(text)
}

/// Where coded pair `i` (0..180) of a 45-byte block goes (same as the header's).
fn interleave_9_20(i: usize) -> usize {
    (i / 9) * 2 + (i % 9) * 40
}

/// Write the Voice FR mode data channel (the first 45 channel bytes) of `frame`.
// [@ANCHOR: ham_digital_modes:ysf_voice_fr_dch_set]
pub fn ysf_voice_fr_dch_set(frame: &mut YsfFrame, text: &[u8; 20]) {
    let mut input = [0u8; 23];
    input[..20].copy_from_slice(text);
    let crc = ysf_crc16(text);
    input[20] = (crc >> 8) as u8;
    input[21] = crc as u8;
    let mut coded = [0u8; 45];
    for (i, (g1, g2)) in ysf_conv_encode(&input, 180).into_iter().enumerate() {
        let n = interleave_9_20(i);
        put_bit(&mut coded, n, g1);
        put_bit(&mut coded, n + 1, g2);
    }
    for (i, &byte) in coded.iter().enumerate() {
        frame.blocks[i / 18][i % 18] = byte;
    }
}

/// Read the Voice FR mode data channel; `None` when the CRC fails after error correction.
// [@ANCHOR: ham_digital_modes:ysf_voice_fr_dch_get]
pub fn ysf_voice_fr_dch_get(frame: &YsfFrame) -> Option<[u8; 20]> {
    let coded: Vec<u8> = (0..45).map(|i| frame.blocks[i / 18][i % 18]).collect();
    let bits = ysf_viterbi_decode(180, |i| {
        let n = interleave_9_20(i);
        (bit(&coded, n), bit(&coded, n + 1))
    });
    let mut bytes = [0u8; 22];
    for (i, &b) in bits[..176].iter().enumerate() {
        put_bit(&mut bytes, i, b);
    }
    if ysf_crc16(&bytes[..20]) != ((bytes[20] as u16) << 8 | bytes[21] as u16) {
        return None;
    }
    bytes[..20].try_into().ok()
}

// [@ANCHOR: ham_digital_modes_ysf_callsign_field]
/// Which callsign a text segment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YsfCallsignField {
    Destination,
    Source,
    Downlink,
    Uplink,
}

/// The callsigns a frame carries, as (field, text) pairs, judged from the FICH (frame information, data type and
/// frame number) and read from the channel blocks. Frames without callsign text, or with a failing CRC, give none.
// [@ANCHOR: ham_digital_modes:ysf_callsign_segments]
pub fn ysf_callsign_segments(frame: &YsfFrame, fich: &YsfFich) -> Vec<(YsfCallsignField, String)> {
    use YsfCallsignField::*;
    let pair = |text: [u8; 20], a: YsfCallsignField, b: YsfCallsignField| {
        vec![
            (a, ysf_callsign_text(&text[..10])),
            (b, ysf_callsign_text(&text[10..])),
        ]
    };
    let fn_ = fich.frame_number();
    let mut out = Vec::new();
    match (fich.fi(), fich.dt()) {
        // A header frame is laid out like Data FR mode.
        (0, _) | (1, 1) => {
            if fich.fi() == 0 || fn_ == 0 {
                if let Some(t) = ysf_frame_csd(frame, YsfCsd::First) {
                    out.extend(pair(t, Destination, Source));
                }
                if let Some(t) = ysf_frame_csd(frame, YsfCsd::Second) {
                    out.extend(pair(t, Downlink, Uplink));
                }
            }
        }
        (1, 0) => {
            let fields = match fn_ {
                0 => Some((Destination, Source)),
                1 => Some((Downlink, Uplink)),
                _ => None,
            };
            if let (Some((a, b)), Some(t)) = (fields, ysf_frame_csd(frame, YsfCsd::First)) {
                out.extend(pair(t, a, b));
            }
        }
        (1, 2) => {
            let field = match fn_ {
                0 => Some(Destination),
                1 => Some(Source),
                2 => Some(Downlink),
                3 => Some(Uplink),
                _ => None,
            };
            if let (Some(f), Some(t)) = (field, ysf_vd2_dch_get(frame)) {
                out.push((f, ysf_callsign_text(&t)));
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ysf_header::ysf_frame_set_csd;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    fn empty() -> YsfFrame {
        YsfFrame {
            fich_air: [0; 25],
            blocks: [[0; 18]; 5],
        }
    }

    fn from_hex(hex: &str) -> YsfFrame {
        let bytes = unhex(hex);
        let mut f = empty();
        for (i, block) in f.blocks.iter_mut().enumerate() {
            block.copy_from_slice(&bytes[i * 18..i * 18 + 18]);
        }
        f
    }

    fn fich(fi: u8, dt: u8, frame_number: u8) -> YsfFich {
        let mut f = YsfFich::default();
        f.set_fi(fi);
        f.set_dt(dt);
        f.set_frame_number(frame_number);
        f
    }

    const VD2: [(&str, &str); 3] = [
        ("CQCQCQ    ", "e4546b6ea700000000000000000000000000ab5fe60649000000000000000000000000003d7cd57433000000000000000000000000003fa907e068000000000000000000000000001b4261d92000000000000000000000000000"),
        ("W1AW      ", "cc7c636e40000000000000000000000000009b6cfa06d30000000000000000000000000011b115742900000000000000000000000000dbe117e087000000000000000000000000005734f1d9b400000000000000000000000000"),
        ("SRC-REPEAT", "f66300b2fb000000000000000000000000008b7e9a88d2000000000000000000000000000e497ec36a00000000000000000000000000feb72558cb000000000000000000000000005462250b0800000000000000000000000000"),
    ];
    const VFR: [(&str, &str); 2] = [
        ("303132333435363738394142434445464748494a", "060ced8bef340e3a12ffe31ceb6f6a8eb6af785b39a1fe9a6ad8db8435a047d2346a7dda8094615f110daa8a84"),
        ("0102030405060708090a0b0c0d0e0f1011121314", "1f3aa4e87220ef7fbd9e33488ed1c401b0f892db0dd4d0006f3abf6c5d75138d86c56fdcc5fe15686435b3da34"),
    ];

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd2_encode]
    #[test]
    fn vd2_encode_gives_the_oracle_coded_bytes() {
        for (text, hex) in VD2 {
            let coded = vd2_encode(text.as_bytes().try_into().unwrap());
            for (i, block) in from_hex(hex).blocks.iter().enumerate() {
                assert_eq!(coded[i * 5..i * 5 + 5], block[..5], "{text} block {i}");
            }
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd2_dch_set]
    #[test]
    fn vd2_data_channel_matches_the_oracle() {
        for (text, hex) in VD2 {
            let mut f = empty();
            ysf_vd2_dch_set(&mut f, text.as_bytes().try_into().unwrap());
            assert_eq!(f, from_hex(hex), "{text}");
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_vd2_dch_get]
    #[test]
    fn vd2_data_channel_decodes_with_errors_and_rejects_noise() {
        for (text, hex) in VD2 {
            let mut f = from_hex(hex);
            for (b, m) in [(0usize, 0x80u8), (2, 0x08), (4, 0x01)] {
                f.blocks[b][b % 5] ^= m;
            }
            assert_eq!(ysf_vd2_dch_get(&f).unwrap(), text.as_bytes());
        }
        let mut f = empty();
        let mut x = 5u32;
        for b in f.blocks.iter_mut().flat_map(|b| b[..5].iter_mut()) {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (x >> 24) as u8;
        }
        assert_eq!(ysf_vd2_dch_get(&f), None);
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_voice_fr_dch_set]
    #[test]
    fn voice_fr_data_channel_matches_the_oracle() {
        for (text_hex, coded_hex) in VFR {
            let mut f = empty();
            ysf_voice_fr_dch_set(&mut f, &unhex(text_hex).try_into().unwrap());
            let got: Vec<u8> = (0..45).map(|i| f.blocks[i / 18][i % 18]).collect();
            assert_eq!(got, unhex(coded_hex));
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_voice_fr_dch_get]
    #[test]
    fn voice_fr_data_channel_decodes_with_errors() {
        for (text_hex, coded_hex) in VFR {
            let coded = unhex(coded_hex);
            let mut f = empty();
            for (i, &b) in coded.iter().enumerate() {
                f.blocks[i / 18][i % 18] = b;
            }
            f.blocks[0][3] ^= 0x10;
            f.blocks[2][7] ^= 0x02;
            assert_eq!(ysf_voice_fr_dch_get(&f).unwrap().to_vec(), unhex(text_hex));
        }
        assert_eq!(ysf_voice_fr_dch_get(&empty()), None);
    }

    // Tests [@ANCHOR: ham_digital_modes:ysf_callsign_segments]
    #[test]
    fn callsign_segments_follow_mode_and_frame_number() {
        use YsfCallsignField::*;
        let mut f = empty();
        ysf_frame_set_csd(&mut f, YsfCsd::First, b"CQCQCQ    W1AW      ");
        ysf_frame_set_csd(&mut f, YsfCsd::Second, b"DOWNLINK  UPLINK    ");
        let all = vec![
            (Destination, "CQCQCQ".to_string()),
            (Source, "W1AW".to_string()),
            (Downlink, "DOWNLINK".to_string()),
            (Uplink, "UPLINK".to_string()),
        ];
        assert_eq!(ysf_callsign_segments(&f, &fich(0, 0, 0)), all);
        assert_eq!(ysf_callsign_segments(&f, &fich(1, 1, 0)), all);
        assert!(ysf_callsign_segments(&f, &fich(1, 1, 3)).is_empty());
        assert_eq!(ysf_callsign_segments(&f, &fich(1, 0, 0)), all[..2]);
        assert_eq!(
            ysf_callsign_segments(&f, &fich(1, 0, 1)),
            [
                (Downlink, "CQCQCQ".to_string()),
                (Uplink, "W1AW".to_string())
            ]
        );
        assert!(ysf_callsign_segments(&f, &fich(1, 0, 4)).is_empty());
        // Voice FR and a frame with no valid text carry none.
        assert!(ysf_callsign_segments(&f, &fich(1, 3, 0)).is_empty());
        assert!(ysf_callsign_segments(&empty(), &fich(1, 1, 0)).is_empty());
        // VD2: one field per frame number.
        for (n, field) in [(0, Destination), (1, Source), (2, Downlink), (3, Uplink)] {
            let mut g = empty();
            ysf_vd2_dch_set(&mut g, b"N0CALL    ");
            assert_eq!(
                ysf_callsign_segments(&g, &fich(1, 2, n)),
                [(field, "N0CALL".to_string())]
            );
        }
        assert!(ysf_callsign_segments(&empty(), &fich(1, 2, 0)).is_empty());
        let mut g = empty();
        ysf_vd2_dch_set(&mut g, b"N0CALL    ");
        assert!(ysf_callsign_segments(&g, &fich(1, 2, 6)).is_empty());
    }
}
