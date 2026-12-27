// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 short-frame ("MSK40") tests against golden values produced by WSJT-X (the oracle, see
//! tools/msk144_oracle/msk40_frames.f90): the call-pair hash, the 40 channel tones, then loopback
//! through our own audio and decoder.
use ham_digital_modes::msk144::short::{self, SHORT_SAMPLES, SHORT_TONES};

struct Golden {
    msg: String,
    ichk: u32,
    hash: u16,
    tones: Vec<u8>,
}

fn golden() -> Vec<Golden> {
    include_str!("../msk144_data/oracle_golden_msk40.txt")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            Golden {
                msg: f[0].into(),
                ichk: f[1].parse().unwrap(),
                hash: f[3].parse().unwrap(),
                tones: f[4].bytes().map(|c| c - b'0').collect(),
            }
        })
        .collect()
}

fn calls_of(msg: &str) -> String {
    short::parse(msg).unwrap().0
}

#[test]
// Tests [@ANCHOR: msk40_lookup3]
// Tests [@ANCHOR: msk40_hash12]
fn call_pair_hash_matches_wsjtx() {
    let g = golden();
    assert!(g.len() >= 80);
    for e in &g {
        assert_eq!(short::hash12(&calls_of(&e.msg)), e.hash, "{}", e.msg);
    }
    // Case and blank runs do not matter.
    assert_eq!(short::hash12("k1abc   w9xyz"), short::hash12("K1ABC W9XYZ"));
}

#[test]
// Tests [@ANCHOR: msk40_parse]
// Tests [@ANCHOR: msk40_encode32]
// Tests [@ANCHOR: msk40_tones_from_message]
// Tests [@ANCHOR: msk40_tones]
fn tones_match_wsjtx() {
    for e in &golden() {
        let t = if e.ichk >= 10000 {
            short::tones_from_message((e.ichk - 10000) as u16)
        } else {
            short::tones(&e.msg).unwrap()
        };
        assert_eq!(t.to_vec(), e.tones, "{} ichk {}", e.msg, e.ichk);
    }
}

#[test]
fn texts_that_are_not_short_messages_are_refused() {
    for bad in [
        "CQ K1ABC FN42",
        "<K1ABC> +00",
        "<K1ABC W9XYZ> +99",
        "K1ABC W9XYZ> +00",
        "<A B C> 73",
    ] {
        assert!(short::tones(bad).is_none(), "{bad}");
    }
}

fn noise(n: usize, sigma: f32, seed: &mut u64) -> Vec<f32> {
    let mut u = || {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((*seed >> 33) as f32 / (1u64 << 31) as f32).max(1e-9)
    };
    (0..n)
        .map(|_| sigma * (-2.0 * u().ln()).sqrt() * (std::f32::consts::TAU * u()).cos())
        .collect()
}

#[test]
// Tests [@ANCHOR: msk40_modulate]
// Tests [@ANCHOR: msk40_bp_decode]
// Tests [@ANCHOR: msk40_decode_frame]
// Tests [@ANCHOR: msk40_decode_audio]
// Tests [@ANCHOR: msk40_text_for]
// Tests [@ANCHOR: msk40_pulse]
// Tests [@ANCHOR: msk40_short_frame_struct]
fn loopback_decodes_every_report() {
    let calls = "K1ABC W9XYZ";
    for (r, name) in short::REPORTS.iter().enumerate() {
        let text = format!("<{calls}> {name}");
        let tones = short::tones(&text).unwrap();
        let mut audio = vec![0f32; 100];
        audio.extend(short::modulate(&tones, 1500.0, 0.5, 4));
        let (start, f) = short::decode_audio(&audio, 1500.0, 0.0).expect(&text);
        assert!(start < audio.len() - SHORT_SAMPLES);
        assert_eq!((f.hash, f.report), (short::hash12(calls), r), "{text}");
        let got = short::text_for(&f, calls);
        if r >= 7 {
            assert_eq!(got.as_deref(), Some(text.as_str()));
        } else {
            assert!(
                got.is_none(),
                "reports below R-03 are not accepted as replies"
            );
        }
        assert!(short::text_for(&f, "G4ABC PA9XYZ").is_none());
    }
}

#[test]
// Tests [@ANCHOR: msk40_decode_audio]
fn loopback_survives_noise_and_a_frequency_offset() {
    let calls = "W9XYZ K1ABC";
    let tones = short::tones(&format!("<{calls}> R+10")).unwrap();
    let mut seed = 7u64;
    let mut ok = 0;
    for _ in 0..10 {
        let mut audio = short::modulate(&tones, 1503.0, 0.5, 6);
        // About +2 dB per-sample SNR in 2.4 kHz of noise bandwidth around the signal.
        for (a, n) in audio
            .iter_mut()
            .zip(noise(6 * SHORT_SAMPLES, 0.35, &mut seed))
        {
            *a += n;
        }
        if let Some((_, f)) = short::decode_audio(&audio, 1500.0, 2.0) {
            if short::text_for(&f, calls).as_deref() == Some("<W9XYZ K1ABC> R+10") {
                ok += 1;
            }
        }
    }
    assert!(ok >= 8, "decoded {ok} of 10");
}

#[test]
// Tests [@ANCHOR: msk40_decode_audio]
// Tests [@ANCHOR: msk40_candidates]
// Tests [@ANCHOR: msk40_sync_template]
// Tests [@ANCHOR: msk40_sync_correlation]
fn a_weak_ping_off_frequency_is_found_in_a_second_of_noise() {
    let calls = "W9XYZ K1ABC";
    let tones = short::tones(&format!("<{calls}> RRR")).unwrap();
    let mut seed = 11u64;
    let mut ok = 0;
    for _ in 0..20 {
        let mut audio = noise(12_000, 0.5, &mut seed);
        for (a, x) in audio[5000..]
            .iter_mut()
            .zip(short::modulate(&tones, 1517.0, 0.5, 6))
        {
            *a += x;
        }
        if let Some((_, f)) = short::decode_audio(&audio, 1500.0, 0.0) {
            if short::text_for(&f, calls).is_some() {
                ok += 1;
            }
        }
    }
    assert!(ok >= 16, "decoded {ok} of 20");
}

#[test]
fn noise_alone_does_not_decode_to_our_call_pair() {
    let mut seed = 99u64;
    for _ in 0..5 {
        let audio = noise(6 * SHORT_SAMPLES, 0.5, &mut seed);
        if let Some((_, f)) = short::decode_audio(&audio, 1500.0, 0.0) {
            assert!(short::text_for(&f, "K1ABC W9XYZ").is_none());
        }
    }
    assert_eq!(SHORT_TONES, 40);
}
