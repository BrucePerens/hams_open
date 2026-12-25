// SPDX-License-Identifier: AGPL-3.0-or-later
//! A Hound reacts to a real Fox transmission: the Fox waveform through our own receiver into `Hound`.
use ham_digital_modes::ft8::Ft8Decoder;
use ham_digital_modes::ftx::{fox, hound::Hound};

fn hear(msgs: &[&str]) -> Vec<(String, i32, f32)> {
    let w = fox::waveform(msgs, 300.0).unwrap();
    let mut audio = vec![0f32; 24_000];
    audio.extend(w.iter().map(|s| s * 0.5));
    audio.resize(15 * 48_000, 0.0);
    let mut d = Ft8Decoder::new(48_000, 200.0, 3000.0).unwrap();
    d.feed(&audio);
    d.decode()
}

#[test]
// Tests [@ANCHOR: ftx_hound_on_decode]
fn hounds_answer_and_log_from_one_fox_transmission() {
    let heard = hear(&["K1ABC KH1DX -13", "G4AAA RR73; W9XYZ <KH1DX> -10"]);
    assert!(heard.len() >= 2, "{heard:?}");
    // K1ABC gets a report: reply on the slot's frequency (300 Hz).
    let mut k1abc = Hound::new("K1ABC", "KH1DX");
    let mut replies = Vec::new();
    for (t, snr, hz) in &heard {
        replies.extend(k1abc.on_decode(t, *snr, hz.round() as i32).reply);
    }
    assert_eq!(replies.len(), 1, "{heard:?}");
    assert!(replies[0].0.starts_with("KH1DX K1ABC R"), "{replies:?}");
    assert!((replies[0].1 - 300).abs() <= 3, "{replies:?}");
    // W9XYZ gets its report in the second half of the same message at 360 Hz; G4AAA is logged.
    let mut w9xyz = Hound::new("W9XYZ", "KH1DX");
    let mut g4aaa = Hound::new("G4AAA", "KH1DX");
    let (mut r, mut done) = (Vec::new(), false);
    for (t, snr, hz) in &heard {
        r.extend(w9xyz.on_decode(t, *snr, hz.round() as i32).reply);
        done |= g4aaa.on_decode(t, *snr, hz.round() as i32).qso_complete;
    }
    assert_eq!(r.len(), 1, "{heard:?}");
    assert!((r[0].1 - 360).abs() <= 3, "{r:?}");
    assert!(done, "{heard:?}");
}
