// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 encoder tests: the code words WSJT-X's own encoder gives (tes../fixtures/q65/codewords.txt, made by tools/q65_oracle),
//! the message layout, the sync positions and the audio length (docs/references/Q65_SPEC.md).
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::{
    channel_tones, crc12, encode, message_symbols, samples_per_symbol, submode_multiplier,
    waveform, SYNC_POSITIONS,
};

fn golden() -> Vec<([u8; 13], Vec<u8>)> {
    let text = include_str!("../fixtures/q65/codewords.txt");
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (a, b) = l.split_once('|').unwrap();
            let msg: Vec<u8> = a.split_whitespace().map(|v| v.parse().unwrap()).collect();
            let code: Vec<u8> = b.split_whitespace().map(|v| v.parse().unwrap()).collect();
            (msg.try_into().unwrap(), code)
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: q65_encode]
// Tests [@ANCHOR: q65_crc12]
// Tests [@ANCHOR: ham_digital_modes:q65_field_powers]
fn the_code_words_match_wsjtxs_own_encoder() {
    let vectors = golden();
    assert_eq!(vectors.len(), 16);
    for (msg, code) in vectors {
        assert_eq!(encode(&msg).to_vec(), code, "message {msg:?}");
    }
}

#[test]
// Tests [@ANCHOR: q65_crc12]
fn the_crc_of_nothing_is_nothing_and_changes_with_any_symbol() {
    assert_eq!(crc12(&[0; 13]), [0, 0]);
    let mut m = [0u8; 13];
    m[5] = 1;
    assert_ne!(crc12(&m), [0, 0]);
}

#[test]
// Tests [@ANCHOR: q65_message_symbols]
fn the_77_bits_become_twelve_six_bit_symbols_and_a_last_one_doubled() {
    let mut bits = [0u8; 77];
    bits[5] = 1; // symbol 0, least significant bit
    bits[6] = 1; // symbol 1, most significant bit
    bits[76] = 1; // last bit of the last five: becomes the 2s bit
    let s = message_symbols(&bits);
    assert_eq!(s[0], 1);
    assert_eq!(s[1], 32);
    assert_eq!(s[12], 2);
    assert_eq!(&s[2..12], &[0; 10]);
}

#[test]
// Tests [@ANCHOR: q65_message_symbols]
fn a_grid_field_of_32373_is_sent_as_rr73() {
    let set = |v: u32| {
        let mut bits = [0u8; 77];
        for k in 0..15 {
            bits[59 + k] = ((v >> (14 - k)) & 1) as u8;
        }
        bits
    };
    assert_eq!(message_symbols(&set(32373)), message_symbols(&set(32403)));
    assert_ne!(message_symbols(&set(32372)), message_symbols(&set(32403)));
}

#[test]
// Tests [@ANCHOR: q65_channel_tones]
fn sync_is_tone_zero_at_its_22_places_and_data_is_tones_1_to_64() {
    let bits = pack77("CQ K6BP CM87").unwrap();
    let tones = channel_tones(&bits);
    assert_eq!(tones.len(), 85);
    for (i, t) in tones.iter().enumerate() {
        if SYNC_POSITIONS.contains(&(i + 1)) {
            assert_eq!(*t, 0, "sync at {}", i + 1);
        } else {
            assert!((1..=64).contains(t), "data at {}: {t}", i + 1);
        }
    }
    let data: Vec<u8> = tones
        .iter()
        .copied()
        .filter(|t| *t != 0)
        .map(|t| t - 1)
        .collect();
    assert_eq!(data, encode(&message_symbols(&bits)).to_vec());
}

#[test]
// Tests [@ANCHOR: q65_submode_multiplier]
// Tests [@ANCHOR: q65_samples_per_symbol]
// Tests [@ANCHOR: q65_waveform]
fn the_audio_is_85_symbols_long_and_a_wrong_period_or_submode_is_refused() {
    let tones = channel_tones(&pack77("CQ K6BP CM87").unwrap());
    let w = waveform(&tones, 1500.0, 'A', 15).unwrap();
    assert_eq!(w.len(), 85 * 1800);
    assert!(w.iter().all(|v| v.abs() <= 1.0));
    assert_eq!(waveform(&tones, 1500.0, 'B', 60).unwrap().len(), 85 * 7200);
    assert!(waveform(&tones, 1500.0, 'F', 15).is_none());
    assert!(waveform(&tones, 1500.0, 'A', 45).is_none());
    assert_eq!(submode_multiplier('c'), Some(4));
    assert_eq!(submode_multiplier('E'), Some(16));
    assert_eq!(samples_per_symbol(300), Some(41472));
    assert_eq!(samples_per_symbol(10), None);
}

#[test]
// Tests [@ANCHOR: q65_waveform]
fn the_tones_sit_where_the_submode_spacing_puts_them() {
    // Symbol 1 is the sync tone (0): a pure tone at f0. Symbol 2 carries tone t: f0 + t * baud * multiplier.
    let mut tones = [0u8; 85];
    tones[1] = 10;
    let fs = 12_000.0f64;
    let (f0, nsps) = (1000.0f64, 1800usize);
    let w = waveform(&tones, f0, 'B', 15).unwrap();
    let freq = |s: &[f32]| {
        // zero crossings of the real signal, upward
        let n = s.windows(2).filter(|p| p[0] < 0.0 && p[1] >= 0.0).count();
        n as f64 * fs / s.len() as f64
    };
    let baud = fs / nsps as f64;
    assert!((freq(&w[..nsps]) - f0).abs() < baud);
    let want = f0 + 10.0 * baud * 2.0;
    assert!(
        (freq(&w[nsps..2 * nsps]) - want).abs() < baud,
        "{} vs {want}",
        freq(&w[nsps..2 * nsps])
    );
}
