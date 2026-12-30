// SPDX-License-Identifier: AGPL-3.0-or-later
//! A Q65 signal that arrives late (an EME echo path, about 2.5 s) and runs past the end of its period's recording is still found
//! when the search is told to look that far.
use super::q65_common::period_audio;
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{decode_audio, SearchParams};

#[test]
// Tests [@ANCHOR: q65_find_candidates]
fn a_late_start_running_off_the_recording_still_decodes() {
    let p = SearchParams {
        period_s: 15,
        submode: 'A',
        f_min_hz: 1400.0,
        f_max_hz: 1600.0,
        dt_max_s: 3.0,
    };
    // 0.5 s nominal plus 2.7 s of path: the 12.75 s frame ends 0.95 s after the period does.
    for late_s in [2.5, 2.7] {
        let start = ((0.5 + late_s) * 12_000.0) as usize;
        let audio = period_audio("CQ K6BP CM87", 1500.0, 'A', 15, start, Some(-18.0), 7);
        let audio = &audio[..audio.len().min(15 * 12_000)];
        let got = decode_audio(audio, &p);
        assert!(
            got.iter()
                .any(|d| d.bits77 == pack77("CQ K6BP CM87").unwrap()),
            "{late_s}: {got:?}"
        );
    }
}
