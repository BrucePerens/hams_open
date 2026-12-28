// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 period timing: every sequence length (15, 30, 60, 120, 300 s) has its transmission fit inside the period from the nominal start
//! (0.5 s after the period start for 15 and 30 s, 1 s for the longer ones), and the receiver reads it with the dt it was sent at.
use super::q65_common::period_audio;
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{decode_audio, SearchParams};
use ham_digital_modes::q65::{samples_per_symbol, CHANNEL_SYMBOLS, SAMPLE_RATE};

fn nominal_start(period_s: u32) -> usize {
    if period_s <= 30 {
        SAMPLE_RATE as usize / 2
    } else {
        SAMPLE_RATE as usize
    }
}

#[test]
// Tests [@ANCHOR: q65_samples_per_symbol]
fn the_transmission_ends_inside_the_period_with_the_nominal_start_and_a_second_of_slack() {
    for period in [15u32, 30, 60, 120, 300] {
        let len = CHANNEL_SYMBOLS * samples_per_symbol(period).unwrap();
        let room = period as usize * SAMPLE_RATE as usize;
        assert!(nominal_start(period) + len <= room, "period {period}");
        // 1 s late (the largest dt the search allows) still ends inside the period.
        assert!(
            nominal_start(period) + SAMPLE_RATE as usize + len <= room,
            "period {period} late"
        );
        // The transmission uses between 83 and 98 percent of the period.
        let used = len as f64 / room as f64;
        assert!((0.83..0.98).contains(&used), "period {period}: {used}");
    }
}

#[test]
// Tests [@ANCHOR: q65_decode_audio]
fn every_period_length_decodes_at_its_nominal_start_and_a_late_one() {
    let text = "CQ K6BP CM87";
    for (period, sub) in [(15u32, 'A'), (30, 'B'), (60, 'A'), (120, 'C'), (300, 'A')] {
        for late in [0usize, 5000] {
            let start = nominal_start(period) + late;
            let audio = period_audio(text, 1234.7, sub, period, start, Some(-10.0), 5);
            assert_eq!(audio.len(), period as usize * 12_000);
            let p = SearchParams {
                period_s: period,
                submode: sub,
                f_min_hz: 1100.0,
                f_max_hz: 1400.0,
                dt_max_s: 1.0,
            };
            let d = decode_audio(&audio, &p);
            let hit = d
                .iter()
                .find(|x| x.bits77 == pack77(text).unwrap())
                .unwrap_or_else(|| panic!("period {period} late {late}: {d:?}"));
            assert!((hit.f0_hz - 1234.7).abs() < 1.5, "f0 {}", hit.f0_hz);
            // The start is found to within a tenth of a symbol, which is 0.15 s at 15 s and 0.35 s at 300 s.
            let tenth_symbol = samples_per_symbol(period).unwrap() as f64 / 12_000.0 / 10.0;
            assert!(
                (hit.dt_s - late as f64 / 12000.0).abs() < tenth_symbol,
                "period {period} dt {}",
                hit.dt_s
            );
        }
    }
}
