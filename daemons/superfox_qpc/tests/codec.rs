// SPDX-License-Identifier: CC0-1.0
//! The vectors are outputs of WSJT-X v3.3.0-beta11's compiled encoder (`sfqpc_enc`) for these two messages.

use superfox_qpc::{crc, decode, encode, rx, sim, tones};

#[rustfmt::skip]
const COUNTING: [u8; 128] = [
    0, 0, 1, 3, 3, 7, 7, 18, 6, 1, 15, 30, 12, 25, 24, 45,
    10, 6, 6, 31, 6, 21, 18, 45, 30, 53, 57, 34, 60, 30, 27, 21,
    11, 27, 27, 23, 29, 43, 46, 23, 23, 40, 35, 20, 56, 55, 55, 6,
    32, 18, 61, 4, 57, 54, 26, 39, 46, 19, 52, 39, 41, 63, 21, 49,
    14, 23, 19, 33, 18, 34, 10, 2, 44, 50, 57, 24, 57, 24, 49, 25,
    47, 58, 63, 22, 60, 27, 52, 22, 31, 45, 36, 15, 34, 52, 25, 10,
    42, 35, 38, 26, 35, 33, 12, 40, 18, 52, 58, 61, 34, 25, 49, 29,
    42, 1, 43, 34, 44, 23, 19, 51, 0, 36, 6, 37, 24, 58, 56, 1,
];

#[rustfmt::skip]
const RANDOM_INFO: [u8; 50] = [
    120, 46, 77, 51, 104, 67, 62, 127, 90, 106, 55, 79, 84, 19, 52, 119,
    37, 54, 105, 14, 89, 106, 119, 31, 35, 83, 99, 84, 88, 51, 83, 109,
    106, 81, 54, 104, 58, 52, 10, 57, 4, 66, 81, 107, 28, 84, 59, 60,
    118, 93,
];

#[rustfmt::skip]
const RANDOM: [u8; 128] = [
    0, 120, 46, 27, 51, 35, 94, 13, 62, 57, 74, 89, 103, 127, 115, 69,
    55, 27, 10, 116, 115, 99, 62, 35, 96, 89, 111, 0, 119, 5, 43, 100,
    79, 18, 87, 20, 22, 21, 71, 84, 18, 52, 76, 45, 87, 88, 99, 17,
    41, 27, 34, 17, 7, 63, 118, 16, 29, 62, 56, 30, 22, 72, 106, 90,
    52, 31, 66, 102, 106, 125, 95, 73, 48, 100, 28, 30, 4, 27, 72, 59,
    104, 23, 13, 98, 65, 86, 84, 12, 5, 111, 82, 44, 127, 10, 123, 113,
    71, 73, 7, 85, 115, 119, 122, 44, 32, 85, 38, 86, 8, 0, 100, 83,
    74, 43, 25, 59, 9, 54, 32, 3, 68, 52, 57, 14, 34, 123, 6, 115,
];

fn sample_info() -> [u8; 50] {
    let payload: [u8; crc::PAYLOAD] = std::array::from_fn(|i| (i * 37 % 128) as u8);
    crc::info_from_payload(&payload)
}

#[test]
fn encoder_matches_wsjtx() {
    assert_eq!(encode(&std::array::from_fn(|i| i as u8)), COUNTING);
    assert_eq!(encode(&RANDOM_INFO), RANDOM);
}

#[test]
fn list_decoder_corrects_erasures_and_errors() {
    let info = sample_info();
    let x = encode(&info);
    let mut rng = sim::Rng(11);
    let channel: Vec<decode::Dist> = x[1..]
        .iter()
        .map(|&s| {
            // about a quarter of the symbols erased and one in twelve wrong, at random places
            let mut d = [1.0f32; 128];
            let draw = rng.next_u64() % 12;
            if draw >= 3 {
                let seen = if draw == 3 { s ^ 5 } else { s };
                d[usize::from(seen)] = 1000.0;
            }
            d
        })
        .collect();
    assert_eq!(decode::decode(&channel, 256), Some(info));
}

#[test]
fn receiver_decodes_a_noisy_period_and_rejects_noise() {
    let info = sample_info();
    let symbols = tones(&info);
    let audio = |signal| -> Vec<f32> {
        let mut rng = sim::Rng(7);
        sim::period(signal, -14.0, 752.0, 0.2, None, &mut rng)
            .into_iter()
            .map(f32::from)
            .collect()
    };
    let found = rx::decode_audio(&audio(Some(&symbols)), &rx::Config::default())
        .expect("decodes at -14 dB");
    assert_eq!(found.info, info);
    assert!(rx::decode_audio(&audio(None), &rx::Config::default()).is_none());
}

#[test]
fn receiver_decodes_under_strong_carriers_and_overlapping_ft8() {
    let info = sample_info();
    let symbols = tones(&info);
    let decodes = |snr, interfere: &dyn Fn(&mut Vec<i16>, &mut sim::Rng)| {
        let mut rng = sim::Rng(3);
        let mut audio = sim::period(Some(&symbols), snr, 751.0, 0.1, None, &mut rng);
        interfere(&mut audio, &mut rng);
        let audio: Vec<f32> = audio.into_iter().map(f32::from).collect();
        rx::decode_audio(&audio, &rx::Config::default()).map(|d| d.info)
    };
    // 30 dB above the SuperFox signal, one between bins among the data tones
    assert_eq!(
        decodes(-14.0, &|audio, _| sim::add_carrier(audio, 16.0, 1203.7)),
        Some(info)
    );
    // three FT8 stations, each 20 dB above it
    let ft8 = |audio: &mut Vec<i16>, rng: &mut sim::Rng| {
        for freq in [900.0, 1300.0, 1800.0] {
            sim::add_ft8(audio, 8.0, freq, 0.0, None, rng);
        }
    };
    assert_eq!(decodes(-12.0, &ft8), Some(info));
}

#[test]
fn receiver_follows_a_drifting_signal() {
    let info = sample_info();
    let symbols = tones(&info);
    let extra = sim::Extra {
        drift: 8.0,
        ..Default::default()
    };
    let mut rng = sim::Rng(5);
    let audio: Vec<f32> =
        sim::period_with(Some(&symbols), -14.0, 750.0, 0.0, None, &extra, &mut rng)
            .into_iter()
            .map(f32::from)
            .collect();
    let found = rx::decode_audio(&audio, &rx::Config::default()).expect("decodes");
    assert_eq!(found.info, info);
}
