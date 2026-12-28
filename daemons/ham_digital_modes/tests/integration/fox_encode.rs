// SPDX-License-Identifier: AGPL-3.0-or-later
//! Classic FT8 Fox transmit: the multi-slot waveform (docs/references/FOX_SPEC.md) and a round trip
//! through our own FT8 receiver at 48 kHz.
use ham_digital_modes::ft8::Ft8Decoder;
use ham_digital_modes::ftx::fox;

const MSGS: [&str; 3] = ["K1ABC KH1DX -13", "W9XYZ KH1DX -17", "G4AAA KH1DX -09"];

#[test]
// Tests [@ANCHOR: ftx_fox_waveform]
fn waveform_is_one_ft8_slot_at_48k_and_peaks_at_one() {
    let w = fox::waveform(&MSGS, 300.0).unwrap();
    assert_eq!(w.len(), 79 * 7680);
    let peak = w.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!((peak - 1.0).abs() < 1e-4, "{peak}");
}

#[test]
// Tests [@ANCHOR: ftx_fox_waveform]
fn one_to_five_slots_only_and_unpackable_text_refused() {
    assert!(fox::waveform(&[], 300.0).is_none());
    assert!(fox::waveform(&["K1ABC KH1DX -13"; 6], 300.0).is_none());
    assert!(fox::waveform(&["K1ABC KH1DX -13"; 5], 300.0).is_some());
    assert!(fox::waveform(&["@@@@ not a message ~~~"], 300.0).is_none());
}

#[test]
// Tests [@ANCHOR: ftx_fox_waveform]
// Tests [@ANCHOR: ftx_fox_filter]
fn our_receiver_decodes_every_fox_slot() {
    let w = fox::waveform(&MSGS, 300.0).unwrap();
    // FT8 transmissions start 0.5 s into the 15 s slot.
    let mut audio = vec![0f32; 24_000];
    audio.extend(w.iter().map(|s| s * 0.5));
    audio.resize(15 * 48_000, 0.0);
    let mut d = Ft8Decoder::new(48_000, 200.0, 3000.0).unwrap();
    d.feed(&audio);
    let got = d.decode();
    for (i, m) in MSGS.iter().enumerate() {
        let f = 300.0 + 60.0 * i as f32;
        assert!(
            got.iter().any(|(t, _, hz)| t == m && (hz - f).abs() < 3.0),
            "{m} at {f} Hz missing from {got:?}"
        );
    }
}

#[test]
// Tests [@ANCHOR: ftx_fox_filter]
fn the_filter_keeps_power_out_of_the_band_outside_the_slots() {
    let w = fox::waveform(&MSGS, 300.0).unwrap();
    // Slots span 300 Hz .. 300+120+50 Hz; a bin far above (2000 Hz) must be at least 40 dB under.
    let e = |f: f64| {
        let (mut re, mut im) = (0f64, 0f64);
        for (i, s) in w.iter().enumerate() {
            let p = 2.0 * std::f64::consts::PI * f * i as f64 / 48_000.0;
            re += *s as f64 * p.cos();
            im += *s as f64 * p.sin();
        }
        (re * re + im * im).sqrt()
    };
    assert!(e(330.0) > 100.0 * e(2000.0));
}
