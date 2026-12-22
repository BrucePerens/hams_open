// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT9 encoder tests: the tones WSJT-X's own gen9 gives (tests/fixtures/jt9/tones.txt, made by tools/jt9_oracle), the convolutional code,
//! the interleaver and the audio (docs/references/JT9_SPEC.md).
use ham_digital_modes::jt9::{
    channel_tones, encode_message, fast_samples_per_symbol, waveform, SYNC_POSITIONS,
};
use ham_digital_modes::jt_code::{convolutional_encode, encode_bits, interleave};

fn golden() -> Vec<(String, Vec<u8>)> {
    include_str!("../fixtures/jt9/tones.txt")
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
// Tests [@ANCHOR: jt9_encode_message]
// Tests [@ANCHOR: jt9_channel_tones]
// Tests [@ANCHOR: jt65_pack_symbols]
// Tests [@ANCHOR: jt_code_encode_bits]
// Tests [@ANCHOR: jt_code_convolutional_encode]
// Tests [@ANCHOR: jt_code_interleave]
// Tests [@ANCHOR: dm_jt_code_interleave_map]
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
// Tests [@ANCHOR: jt_code_convolutional_encode]
fn the_code_is_linear_and_an_input_bit_shows_up_in_both_outputs_at_once() {
    assert_eq!(convolutional_encode(&[0; 12]), [0u8; 206]);
    // a single 1 as the very first input bit: both generators have their top bit set, so both outputs are 1 at once
    let mut m = [0u8; 12];
    m[0] = 0b100000;
    let one = convolutional_encode(&m);
    assert_eq!(&one[..2], &[1, 1]);
    // linearity
    let a = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let b = [12u8, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1];
    let mut x = [0u8; 12];
    for i in 0..12 {
        x[i] = a[i] ^ b[i];
    }
    let (ca, cb, cx) = (
        convolutional_encode(&a),
        convolutional_encode(&b),
        convolutional_encode(&x),
    );
    for i in 0..206 {
        assert_eq!(cx[i], ca[i] ^ cb[i]);
    }
    // the 31 tail zeros return the register to zero: the last 62 bits depend only on the last input bits
    assert_eq!(&one[200..], &[0u8; 6]);
}

#[test]
// Tests [@ANCHOR: jt_code_interleave]
fn the_interleaver_is_a_permutation_and_bit_reversal_sends_bit_one_to_128() {
    let mut v = [0u8; 206];
    for (i, x) in v.iter_mut().enumerate() {
        *x = (i % 251) as u8;
    }
    let mut seen: Vec<u8> = interleave(&v).to_vec();
    seen.sort();
    let mut want = v.to_vec();
    want.sort();
    assert_eq!(seen, want);
    let mut unit = [0u8; 206];
    unit[1] = 1;
    assert_eq!(interleave(&unit)[128], 1);
    assert_eq!(encode_bits(&[0; 12]), [0u8; 206]);
}

#[test]
// Tests [@ANCHOR: jt9_channel_tones]
fn sync_is_tone_zero_at_its_16_places_and_data_is_tones_1_to_8() {
    let t = channel_tones(&[3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8]);
    for i in 0..85 {
        let sync = SYNC_POSITIONS.contains(&(i + 1));
        assert_eq!(t[i] == 0, sync, "position {}", i + 1);
        assert!(t[i] <= 8);
    }
}

#[test]
// Tests [@ANCHOR: jt9_fast_samples_per_symbol]
fn fast_submodes_halve_the_symbol_from_e_to_h() {
    assert_eq!(
        (4..=7)
            .map(|k| fast_samples_per_symbol(k).unwrap())
            .collect::<Vec<_>>(),
        vec![480, 240, 120, 60]
    );
    assert_eq!(fast_samples_per_symbol(3), None);
}

#[test]
// Tests [@ANCHOR: jt9_waveform]
fn the_audio_is_85_symbols_long_and_the_tones_sit_at_whole_baud_steps() {
    let tones = encode_message("K1ABC W9XYZ EN34").unwrap();
    let nsps = 6912;
    let audio = waveform(&tones, 1500.0, nsps);
    assert_eq!(audio.len(), 85 * nsps);
    let baud = 12000.0 / nsps as f64;
    // sync symbol 1 is tone 0 at f0: count rising zero crossings
    let c = audio[..nsps]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count() as f64;
    assert!((c - 1500.0 * nsps as f64 / 12000.0).abs() <= 1.0);
    let mut one = [0u8; 85];
    one[0] = 5;
    let b = waveform(&one, 1000.0, nsps);
    let c = b[..nsps]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count() as f64;
    assert!((c - (1000.0 + 5.0 * baud) * nsps as f64 / 12000.0).abs() <= 1.0);
}
