// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY encoder tests: golden source words from docs/references/JTTY_SPEC.md section 8, packing
//! frame counts, call28, CRC and tone generation.
use ham_digital_modes::jtty::source::{
    decode_word, encode_atom, pack_call28, unpack_call28, Atom, CallAction,
};
use ham_digital_modes::jtty::{self, pack_text, wire};

fn golden() -> Vec<(Atom, u64)> {
    vec![
        (
            Atom::Call {
                action: CallAction::CqCall,
                call: "K1ABC".into(),
            },
            0x0_26F7_8D41,
        ),
        (
            Atom::Num {
                full: true,
                kind: 0,
                value: 123,
            },
            0x2_0007_B009,
        ),
        (
            Atom::Loc {
                full: true,
                kind: 0,
                token: "CA".into(),
            },
            0x2_001B_A019,
        ),
        (
            Atom::ZoneLoc3 {
                zone: 5,
                token: "NWT".into(),
            },
            0x0_0B79_0D29,
        ),
        (
            Atom::ClassSection {
                count: 1,
                class: 3,
                section: 11,
            },
            0x0_82C5_8029,
        ),
        (
            Atom::NumTime {
                full: true,
                serial: 156,
                minute: 17 * 60 + 49,
            },
            0x2_04E4_2D39,
        ),
        (Atom::Control(0), 0x0_0000_0049),
        (
            Atom::Grid4 {
                full: false,
                grid: "FN42".into(),
            },
            0x0_4A19_8049,
        ),
        (Atom::Text5("HELLO".into()), 0x1_1395_558D),
    ]
}

#[test]
// Tests [@ANCHOR: jtty_encode_atom]
// Tests [@ANCHOR: jtty_base36_value]
// Tests [@ANCHOR: jtty_token_fields]
// Tests [@ANCHOR: jtty_token_text]
// Tests [@ANCHOR: jtty_grid_code]
// Tests [@ANCHOR: jtty_struct30]
fn golden_words_encode_exactly() {
    for (atom, word) in golden() {
        assert_eq!(encode_atom(&atom, true), Some(word), "{atom:?}");
    }
}

#[test]
// Tests [@ANCHOR: jtty_decode_word]
// Tests [@ANCHOR: jtty_decode_struct30]
// Tests [@ANCHOR: jtty_grid_text]
// Tests [@ANCHOR: jtty_atom_render]
fn golden_words_decode_and_render() {
    for (atom, word) in golden() {
        assert_eq!(decode_word(word), Some((atom, true)));
    }
    let r = |w| decode_word(w).unwrap().0.render();
    assert_eq!(r(0x0_26F7_8D41), "CQ K1ABC CQ");
    assert_eq!(r(0x2_0007_B009), "599 123");
    assert_eq!(r(0x2_001B_A019), "599 CA");
    assert_eq!(r(0x0_0B79_0D29), "599 05 NWT");
    assert_eq!(r(0x0_82C5_8029), "1D EMA");
    assert_eq!(r(0x2_04E4_2D39), "599 156 1749");
    assert_eq!(r(0x0_0000_0049), "AGN?");
    assert_eq!(r(0x0_4A19_8049), "FN42");
}

#[test]
fn eom_flag_is_the_last_bit_and_reserved_bit_is_zero() {
    let a = Atom::Num {
        full: true,
        kind: 0,
        value: 123,
    };
    assert_eq!(encode_atom(&a, false), Some(0x2_0007_B008));
    assert_eq!(decode_word(0x2_0007_B008), Some((a, false)));
    // Reserved bit 33 set, the all-zero sentinel and words over 34 bits are invalid.
    assert_eq!(decode_word(0x2_0007_B009 | 2), None);
    assert_eq!(decode_word(0), None);
    assert_eq!(decode_word(1), None);
    assert_eq!(decode_word(1 << 34), None);
}

#[test]
// Tests [@ANCHOR: jtty_pack_call28]
// Tests [@ANCHOR: jtty_unpack_call28]
fn call28_round_trips_and_rejects_non_standard_calls() {
    for c in [
        "K1ABC", "KA1ABC", "W9XYZ", "JA6DEF", "WB9XYZ", "3Y0J", "G4ABC", "R2D",
    ] {
        let n = pack_call28(c).unwrap_or_else(|| panic!("{c}"));
        assert_eq!(unpack_call28(n).as_deref(), Some(c));
    }
    for c in [
        "",
        "AB",
        "QRZ",
        "K1ABCDE",
        "PJ4/K1ABC",
        "K1AB1C",
        "123",
        "k1abc",
        "HELLO",
    ] {
        assert_eq!(pack_call28(c), None, "{c}");
    }
}

#[test]
fn invalid_fields_do_not_encode() {
    assert_eq!(
        encode_atom(
            &Atom::Num {
                full: false,
                kind: 1,
                value: 41
            },
            true
        ),
        None
    );
    assert_eq!(
        encode_atom(
            &Atom::Num {
                full: false,
                kind: 8,
                value: 1
            },
            true
        ),
        None
    );
    assert_eq!(
        encode_atom(
            &Atom::Num {
                full: false,
                kind: 0,
                value: 131_072
            },
            true
        ),
        None
    );
    assert_eq!(encode_atom(&Atom::Control(18), true), None);
    assert_eq!(
        encode_atom(
            &Atom::Grid4 {
                full: false,
                grid: "SA00".into()
            },
            true
        ),
        None
    );
    assert_eq!(
        encode_atom(
            &Atom::ClassSection {
                count: 33,
                class: 0,
                section: 1
            },
            true
        ),
        None
    );
    assert_eq!(
        encode_atom(
            &Atom::Loc {
                full: true,
                kind: 3,
                token: "A".into()
            },
            true
        ),
        None
    );
    assert_eq!(encode_atom(&Atom::Text5("HELL".into()), true), None);
    assert_eq!(encode_atom(&Atom::Text5("hello".into()), true), None);
}

fn frames(text: &str) -> usize {
    pack_text(text).map(|a| a.len()).unwrap_or(0)
}

#[test]
// Tests [@ANCHOR: jtty_pack_text]
// Tests [@ANCHOR: jtty_atom_key]
// Tests [@ANCHOR: jtty_decimal]
// Tests [@ANCHOR: jtty_candidates]
// Tests [@ANCHOR: jtty_normalize_text]
fn packing_uses_the_documented_frame_counts() {
    for (text, n) in [
        ("CQ K1ABC CQ", 1),
        ("CQ KA1ABC CQ", 1),
        ("WB9XYZ", 1),
        ("WB9XYZ TU CQ KA1ABC CQ", 2),
        ("WB9XYZ 599 123", 2),
        ("599 123", 1),
        ("599 MA", 1),
        ("599 FN42", 1),
        ("1D EMA", 1),
        ("599 001", 2),
        ("599 05", 2),
        ("599 BRUCE", 2),
        ("WB9XYZ AGN?", 1),
        ("TU NOW JA6DEF 599 123", 2),
        ("hello  k1abc", 3),
    ] {
        assert_eq!(frames(text), n, "{text}");
    }
    assert_eq!(pack_text(""), None);
    assert_eq!(pack_text("   "), None);
    // 80 characters of text need 16 frames and fit; the 80-char cut keeps it within the limit.
    assert!(frames(&"X".repeat(200)) <= 16);
}

#[test]
// Tests [@ANCHOR: jtty_render_message]
fn packed_messages_render_back_to_the_normalised_text() {
    for text in [
        "CQ K1ABC CQ",
        "WB9XYZ 599 123",
        "HELLO WORLD FROM K1ABC",
        "599 FN42 1D EMA",
        "PJ4/KA1ABC",
    ] {
        let atoms = pack_text(text).unwrap();
        assert_eq!(jtty::source::render_message(&atoms), text);
    }
    let atoms = pack_text("ham  radio, 73!").unwrap();
    assert_eq!(jtty::source::render_message(&atoms), "HAM RADIO, 73!");
    let atoms = pack_text("caf\u{e9} k1abc").unwrap();
    assert_eq!(jtty::source::render_message(&atoms), "CAF# K1ABC");
}

#[test]
fn only_the_last_frame_carries_eom() {
    let words = jtty::encode_message("WB9XYZ 599 123").unwrap();
    assert_eq!(words.len(), 2);
    assert_eq!(words[0] & 1, 0);
    assert_eq!(words[1] & 1, 1);
}

#[test]
// Tests [@ANCHOR: jtty_crc12]
// Tests [@ANCHOR: jtty_tone_of_bits]
// Tests [@ANCHOR: jtty_parity]
// Tests [@ANCHOR: jtty_info_bits]
fn crc_is_zero_remainder_and_detects_a_flipped_bit() {
    // Appending the CRC to the payload leaves a zero remainder when run through the same CRC.
    for w in [0x0_26F7_8D41u64, 0x2_0007_B009, 0x1_1395_558D] {
        let info = wire::info_bits(w);
        assert_eq!(info >> 12, w);
        let mut r = 0u32;
        for i in (0..46).rev() {
            let b = ((info >> i) & 1) as u32;
            r ^= b << 11;
            r = if r & 0x800 != 0 {
                (r << 1) ^ 0x80F
            } else {
                r << 1
            };
            r &= 0xFFF;
        }
        assert_eq!(r, 0);
        assert_ne!(wire::crc12(w ^ 0x10), wire::crc12(w));
    }
}

#[test]
// Tests [@ANCHOR: jtty_tbcc_encode]
// Tests [@ANCHOR: jtty_frame_tones]
fn frame_has_sync_then_46_tail_biting_tones() {
    let t = wire::frame_tones(0x0_26F7_8D41);
    assert_eq!(&t[..13], &wire::SYNC);
    assert_eq!(t.len(), 59);
    assert!(t.iter().all(|x| *x <= 3));
    // Tail-biting: the code is circular, so rotating the 46 information bits by one position
    // rotates the 46 data tones by one position.
    let info = wire::info_bits(0x0_26F7_8D41);
    let rot = ((info << 1) | (info >> 45)) & ((1u64 << 46) - 1);
    let a = wire::tbcc_encode(info);
    let b = wire::tbcc_encode(rot);
    for i in 0..46 {
        assert_eq!(b[i], a[(i + 1) % 46], "rotation {i}");
    }
}

#[test]
// Tests [@ANCHOR: jtty_encode_message]
// Tests [@ANCHOR: jtty_message_tones]
// Tests [@ANCHOR: jtty_synthesize]
// Tests [@ANCHOR: jtty_modulate]
// Tests [@ANCHOR: jtty_pulse]
fn synthesis_has_the_documented_length_and_tone_frequencies() {
    let one = jtty::synthesize("CQ K1ABC CQ", 1500.0).unwrap();
    assert_eq!(one.len(), 59 * 384);
    assert!((one.len() as f64 / 12000.0 - 1.888).abs() < 1e-9);
    let two = jtty::synthesize("WB9XYZ 599 123", 1500.0).unwrap();
    assert_eq!(two.len(), 2 * 59 * 384);
    assert!(one.iter().all(|s| s.abs() <= 1.0));
    // Ramps start and end near zero.
    assert!(one[0].abs() < 0.01 && one[one.len() - 1].abs() < 0.1);
    // A pure tone-3 stream sits 93.75 Hz above tone 0: count zero crossings in the middle.
    for (tone, hz) in [(0u8, 1500.0f64), (3u8, 1593.75)] {
        let w = wire::modulate(&[tone; 20], 1500.0);
        let mid = &w[5 * 384..15 * 384];
        let crossings = mid.windows(2).filter(|p| p[0] < 0.0 && p[1] >= 0.0).count() as f64;
        let measured = crossings / (mid.len() as f64 / 12000.0);
        assert!((measured - hz).abs() < 3.0, "tone {tone}: {measured} Hz");
    }
}
