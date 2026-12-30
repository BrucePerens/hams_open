// SPDX-License-Identifier: AGPL-3.0-or-later
//! Decoding against a list of expected messages reads weaker signals than decoding does, and reports nothing from noise.
use super::q65_common::period_audio;
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{decode_audio, decode_periods_list, Options, SearchParams};

fn expected() -> Vec<[u8; 77]> {
    let callers = [
        "W1AW", "G3XYZ", "JA1ABC", "VK2DEF", "DL5GHI", "PY2JKL", "ZS6MNO", "N0ABC",
    ];
    callers
        .iter()
        .flat_map(|c| {
            ["-20", "R-20", "RRR", "73", "RR73"]
                .iter()
                .map(move |tail| pack77(&format!("K6BP {c} {tail}")).unwrap())
        })
        .collect()
}

fn params() -> SearchParams {
    SearchParams {
        period_s: 15,
        submode: 'A',
        f_min_hz: 1400.0,
        f_max_hz: 1600.0,
        dt_max_s: 1.0,
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:q65_decode_periods_list]
// Tests [@ANCHOR: ham_digital_modes:q65_best_listed]
fn a_listed_caller_is_read_below_the_plain_decoders_threshold_and_noise_gives_nothing() {
    let list = expected();
    let want = pack77("K6BP JA1ABC R-20").unwrap();
    let (mut plain, mut listed) = (0, 0);
    for seed in 1..=20u64 {
        let audio = period_audio(
            "K6BP JA1ABC R-20",
            1500.0,
            'A',
            15,
            6_000,
            Some(-23.0),
            seed * 104729,
        );
        plain += usize::from(
            decode_audio(&audio, &params())
                .iter()
                .any(|d| d.bits77 == want),
        );
        let got = decode_periods_list(&[&audio], &params(), &Options::default(), &list);
        assert!(got.iter().all(|d| d.bits77 == want), "seed {seed}: {got:?}");
        listed += usize::from(!got.is_empty());
    }
    println!("-23 dB: plain {plain}/20, listed {listed}/20");
    assert!(listed > plain + 3, "plain {plain}, listed {listed}");
    for seed in 1..=40u64 {
        let noise = period_audio(
            "CQ K6BP CM87",
            1500.0,
            'A',
            15,
            10_000_000,
            Some(-23.0),
            seed * 7919,
        );
        let got = decode_periods_list(&[&noise], &params(), &Options::default(), &list);
        assert!(got.is_empty(), "seed {seed}: {got:?}");
    }
}
