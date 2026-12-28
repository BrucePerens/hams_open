// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 receiver front end: tone powers and the synchronisation search (docs/references/Q65_SPEC.md section 7).
use super::q65_common::period_audio;
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::channel_tones;
use ham_digital_modes::q65::rx::{find_candidates, symbol_powers, sync_strength};

#[test]
// Tests [@ANCHOR: q65_symbol_powers]
fn the_loudest_tone_of_each_symbol_is_the_one_sent() {
    let tones = channel_tones(&pack77("CQ K6BP CM87").unwrap());
    let audio = period_audio("CQ K6BP CM87", 1000.0, 'B', 15, 6000, None, 1);
    let p = symbol_powers(&audio, 6000, 1000.0, 'B', 15).unwrap();
    assert_eq!(p.len(), 85);
    for (j, row) in p.iter().enumerate() {
        let top = (0..65).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap();
        assert_eq!(top as u8, tones[j], "symbol {j}");
    }
    assert!(symbol_powers(&audio, 6000, 1000.0, 'F', 15).is_none());
    assert!(symbol_powers(&audio, 6000, 1000.0, 'A', 20).is_none());
}

#[test]
// Tests [@ANCHOR: q65_sync_strength]
fn sync_strength_is_high_for_the_sync_pattern_and_near_zero_for_flat_power() {
    let sync_places = [
        1usize, 9, 12, 13, 15, 22, 23, 26, 27, 33, 35, 38, 46, 50, 55, 60, 62, 66, 69, 74, 76, 85,
    ];
    let mut p = vec![1.0f32; 85];
    assert!(sync_strength(&p).abs() < 1e-9);
    for s in sync_places {
        p[s - 1] = 10.0;
    }
    assert!((sync_strength(&p) - 9.0).abs() < 1e-6);
    assert_eq!(sync_strength(&[0.0; 85]), 0.0);
}

#[test]
// Tests [@ANCHOR: q65_find_candidates]
// Tests [@ANCHOR: ham_digital_modes:q65_tone0_powers]
fn the_search_finds_a_signal_off_the_nominal_time_and_frequency_in_noise() {
    // 1234.7 Hz, 0.27 s late (start 6000 + 3240), 15 s period, sub-mode A, -15 dB in 2500 Hz.
    let audio = period_audio("CQ K6BP CM87", 1234.7, 'A', 15, 6000 + 3240, Some(-15.0), 7);
    let c = find_candidates(&audio, 15, 'A', 300.0, 2700.0, 0.5, 1.0, 0.3, 10);
    assert!(!c.is_empty());
    let top = c[0];
    assert!((top.f0_hz - 1234.7).abs() < 1.5, "f0 {}", top.f0_hz);
    assert!((top.start - 9240).abs() < 150, "start {}", top.start);
    assert!(top.sync > 0.5, "sync {}", top.sync);
}

#[test]
// Tests [@ANCHOR: q65_find_candidates]
fn the_search_finds_nothing_in_plain_noise_and_refuses_a_bad_period() {
    let audio = period_audio("CQ K6BP CM87", 1000.0, 'A', 15, 6000, Some(-15.0), 9);
    let noise: Vec<f32> = audio
        .iter()
        .enumerate()
        .map(|(i, _)| if i % 2 == 0 { 0.01 } else { -0.01 })
        .collect();
    assert!(find_candidates(&noise, 15, 'A', 300.0, 2700.0, 0.5, 1.0, 5.0, 10).is_empty());
    assert!(find_candidates(&audio, 17, 'A', 300.0, 2700.0, 0.5, 1.0, 0.3, 10).is_empty());
}
