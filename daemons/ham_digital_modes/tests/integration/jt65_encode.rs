// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT65 encoder tests: the tones WSJT-X's own gen65 gives (tests/fixtures/jt65/tones.txt, made by tools/jt65_oracle), the Reed-Solomon
//! code's defining property, the interleaver and the audio (docs/references/JT65_SPEC.md).
use ham_digital_modes::jt65::unpack_message;
use ham_digital_modes::jt65::{
    channel_tones, encode_message, interleave, mul_alpha_power, pack_message, pack_symbols,
    rs_encode, waveform, BAUD,
};

fn golden() -> Vec<(String, Vec<u8>)> {
    include_str!("../fixtures/jt65/tones.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let mut p = l.split('|');
            let msg = p.next().unwrap().to_string();
            let _ty = p.next().unwrap();
            let tones = p
                .next()
                .unwrap()
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            (msg, tones)
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: jt65_encode_message]
// Tests [@ANCHOR: jt65_pack_message]
// Tests [@ANCHOR: jt65_channel_tones]
// Tests [@ANCHOR: jt65_rs_encode]
// Tests [@ANCHOR: jt65_interleave]
// Tests [@ANCHOR: ham_digital_modes:jt65_char_code]
// Tests [@ANCHOR: ham_digital_modes:jt65_parse_int]
// Tests [@ANCHOR: ham_digital_modes:jt65_grid_number]
// Tests [@ANCHOR: ham_digital_modes:jt65_pack_call]
// Tests [@ANCHOR: ham_digital_modes:jt65_pack_grid]
// Tests [@ANCHOR: ham_digital_modes:jt65_pack_normalised]
fn the_tones_match_wsjtxs_own_encoder() {
    let vectors = golden();
    assert!(vectors.len() >= 28);
    for (msg, tones) in vectors {
        assert_eq!(
            encode_message(&msg).unwrap().to_vec(),
            tones,
            "message {msg:?}"
        );
    }
}

#[test]
// Tests [@ANCHOR: jt65_rs_encode]
// Tests [@ANCHOR: ham_digital_modes:jt65_field_powers]
// Tests [@ANCHOR: ham_digital_modes:jt65_gf_mul]
// Tests [@ANCHOR: ham_digital_modes:jt65_mul_alpha_power]
// Tests [@ANCHOR: ham_digital_modes:jt65_generator]
fn every_code_word_has_the_51_generator_roots() {
    // A word of the code evaluates to zero at alpha^3 .. alpha^53.
    let msg = [5u8, 63, 0, 17, 33, 2, 41, 9, 12, 60, 1, 30];
    let word = rs_encode(&msg);
    assert_eq!(&word[51..], &msg);
    for k in 3..=53usize {
        let mut acc = 0u8;
        for (j, &c) in word.iter().enumerate() {
            acc ^= mul_alpha_power(c, k * j);
        }
        assert_eq!(acc, 0, "root alpha^{k}");
    }
}

#[test]
// Tests [@ANCHOR: jt65_interleave]
fn interleave_is_a_permutation_that_moves_neighbours_nine_apart() {
    let mut v = [0u8; 63];
    for (i, x) in v.iter_mut().enumerate() {
        *x = i as u8;
    }
    let out = interleave(&v);
    let mut seen = out.to_vec();
    seen.sort();
    assert_eq!(seen, (0..63).collect::<Vec<u8>>());
    assert_eq!(out[1], 7);
    assert_eq!(out[9], 1);
}

#[test]
// Tests [@ANCHOR: jt65_channel_tones]
fn sync_is_tone_zero_on_63_places_and_the_flag_swaps_the_phase() {
    let (m, _) = pack_message("K1ABC W9XYZ EN34").unwrap();
    let a = channel_tones(&m, false);
    let b = channel_tones(&m, true);
    assert_eq!(a.iter().filter(|&&t| t == 0).count(), 63);
    assert_eq!(b.iter().filter(|&&t| t == 0).count(), 63);
    for j in 0..126 {
        assert!((a[j] == 0) != (b[j] == 0), "position {j}");
    }
    assert!(a.iter().all(|&t| t == 0 || (2..=65).contains(&t)));
}

#[test]
// Tests [@ANCHOR: jt65_pack_message]
fn unsupported_forms_are_refused_not_changed() {
    assert!(encode_message("RRR").unwrap_err().contains("shorthand"));
    assert!(encode_message("K1ABC/P W9XYZ EN34")
        .unwrap_err()
        .contains("not supported"));
    assert!(encode_message("K1ABCDE W9XYZ EN34")
        .unwrap_err()
        .contains("not supported"));
}

#[test]
// Tests [@ANCHOR: jt65_pack_message]
// Tests [@ANCHOR: ham_digital_modes:jt65_pack_text]
fn case_and_extra_blanks_do_not_matter_and_free_text_keeps_13_characters() {
    assert_eq!(
        encode_message("k1abc  w9xyz en34").unwrap(),
        encode_message("K1ABC W9XYZ EN34").unwrap()
    );
    assert_eq!(
        encode_message("HELLO WORLD 12345").unwrap(),
        encode_message("HELLO WORLD 1").unwrap()
    );
}

#[test]
// Tests [@ANCHOR: jt65_waveform]
fn the_audio_is_126_symbols_long_and_the_tones_sit_where_the_spacing_puts_them() {
    let tones = encode_message("K1ABC W9XYZ EN34").unwrap();
    let fs = 12000.0;
    let audio = waveform(&tones, 1270.0, 1.0, fs);
    assert_eq!(audio.len(), (126.0 * fs / BAUD).round() as usize);
    assert!(audio.iter().all(|s| s.abs() <= 1.0));
    // Count zero crossings over the first symbol (sync tone 0 at f0): about 2 * f0 * symbol time.
    let sps = fs / BAUD;
    let crossings = audio[..sps as usize]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    let expect = (1270.0 * sps / fs) as i64;
    assert!(
        (crossings as i64 - expect).abs() <= 1,
        "{crossings} vs {expect}"
    );
    // Sub-mode B doubles the spacing: a data tone 10 away is 10*2*BAUD higher.
    let mut one = [0u8; 126];
    one[0] = 10;
    let b = waveform(&one, 1000.0, 2.0, fs);
    let c = b[..sps as usize]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count() as f64;
    let want = (1000.0 + 20.0 * BAUD) * sps / fs;
    assert!((c - want).abs() <= 1.0, "{c} vs {want}");
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:jt65_pack_compound]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_split]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_base37]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_lead]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_read_lead]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_grid_field]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_read_grid]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_join]
// Tests [@ANCHOR: ham_digital_modes:jt_compound_prefixes]
// Tests [@ANCHOR: ham_digital_modes:JtCompoundExt]
fn compound_callsigns_unpack_to_what_was_packed() {
    for msg in [
        "CQ ZA/K1ABC",
        "K1ABC ZA/W9XYZ",
        "ZA/K1ABC W9XYZ",
        "K1ABC/P W9XYZ",
        "K1ABC W9XYZ/7",
        "CQ DX 3D2R/K1ABC",
        "QRZ K1ABC/A",
        "DE 1A/K1ABC",
        "CQ DP0/K1ABC FN42",
        "QRZ XX77/W9XYZ",
        "DE W4/G4ABC FN42",
        "CQ K1ABC/QRP",
        "QRZ K1ABC/MM EN34",
        "DE G4ABC/LH",
        "CQ Z/K1ABC",
    ] {
        let symbols = pack_symbols(msg).unwrap();
        assert_eq!(unpack_message(&symbols).as_deref(), Some(msg));
    }
    // No room: a grid with a table entry, a free extension without CQ, QRZ or DE, two compound calls, an unknown form.
    for msg in [
        "CQ ZA/K1ABC FN42",
        "K1ABC/P W9XYZ -15",
        "K1ABC XX77/W9XYZ",
        "XX77/K1ABC W9XYZ",
        "ZA/K1ABC W9XYZ/P",
        "CQ 005 XX77/K1ABC",
        "CQ ABCDE/K1ABC",
        "CQ K1ABC/P/P",
    ] {
        assert!(pack_symbols(msg).is_err(), "{msg}");
    }
}
