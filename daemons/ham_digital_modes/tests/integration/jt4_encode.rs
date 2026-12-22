// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT4 encoder tests: the tones WSJT-X's own gen4 gives (tests/fixtures/jt4/tones.txt, made by tools/jt4_oracle), the sync/data split
//! of each tone, the inverted-sync rule and the audio (docs/references/JT4_SPEC.md).
use ham_digital_modes::jt4::{channel_tones, encode_message, waveform, BAUD, SYNC};
use ham_digital_modes::jt_code::encode_bits;

fn golden() -> Vec<(String, Vec<u8>)> {
    include_str!("../fixtures/jt4/tones.txt")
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
// Tests [@ANCHOR: jt4_encode_message]
// Tests [@ANCHOR: jt4_channel_tones]
fn the_tones_match_wsjtxs_own_encoder() {
    let vectors = golden();
    assert!(vectors.len() >= 36);
    for (msg, tones) in vectors {
        assert_eq!(
            encode_message(&msg).unwrap().to_vec(),
            tones,
            "message {msg:?}"
        );
    }
}

#[test]
// Tests [@ANCHOR: jt4_channel_tones]
fn the_high_bit_of_a_tone_is_the_code_bit_and_the_low_bit_the_sync_bit() {
    let msg = [9u8, 8, 7, 6, 5, 4, 3, 2, 1, 0, 11, 12];
    let bits = encode_bits(&msg);
    let t = channel_tones(&msg, false);
    let inv = channel_tones(&msg, true);
    for i in 0..206 {
        assert_eq!(t[i] >> 1, bits[i]);
        assert_eq!(t[i] & 1, SYNC[i + 1]);
        assert_eq!(inv[i] >> 1, bits[i]);
        assert_eq!(inv[i] & 1, 1 - SYNC[i + 1]);
        assert!(t[i] <= 3);
    }
}

#[test]
// Tests [@ANCHOR: jt4_encode_message]
fn a_minus_followed_by_0_to_3_inverts_the_sync_and_other_text_does_not() {
    let low = |t: &[u8; 206]| (0..206).map(|i| t[i] & 1).collect::<Vec<_>>();
    let sync: Vec<u8> = (0..206).map(|i| SYNC[i + 1]).collect();
    let inv: Vec<u8> = sync.iter().map(|s| 1 - s).collect();
    assert_eq!(low(&encode_message("K1ABC W9XYZ -15").unwrap()), inv);
    assert_eq!(low(&encode_message("K1ABC W9XYZ -33").unwrap()), inv);
    assert_eq!(low(&encode_message("K1ABC W9XYZ -05").unwrap()), inv);
    assert_eq!(low(&encode_message("K1ABC W9XYZ -45").unwrap()), sync);
    assert_eq!(low(&encode_message("K1ABC W9XYZ EN34").unwrap()), sync);
    // a minus before position 9 does not count
    assert_eq!(low(&encode_message("-15 ABC").unwrap()), sync);
}

#[test]
// Tests [@ANCHOR: jt4_waveform]
fn the_audio_is_206_symbols_long_and_sub_modes_scale_the_spacing() {
    let mut one = [0u8; 206];
    one[0] = 3;
    let fs = 12000.0;
    let sps = fs / BAUD;
    let a = waveform(&one, 1000.0, 1.0);
    assert_eq!(a.len(), (206.0 * sps).round() as usize);
    let cross = |x: &[f32]| {
        x[..sps as usize]
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count() as f64
    };
    assert!((cross(&a) - (1000.0 + 3.0 * BAUD) * sps / fs).abs() <= 1.0);
    let c = waveform(&one, 1000.0, 4.0);
    assert!((cross(&c) - (1000.0 + 3.0 * BAUD * 4.0) * sps / fs).abs() <= 1.0);
}
