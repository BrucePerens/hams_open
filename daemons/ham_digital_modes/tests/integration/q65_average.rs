// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 averaging over periods and the Pileup "copied last transmission" bit (the spare 78th bit, shown as `#`).
use super::q65_common::{period_audio, period_audio_copied, Rng};
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{decode_audio, decode_periods, Options, SearchParams};
use ham_digital_modes::q65::{channel_tones, channel_tones_copied, message_symbols_copied};

fn params(period_s: u32) -> SearchParams {
    SearchParams {
        period_s,
        submode: 'A',
        f_min_hz: 1400.0,
        f_max_hz: 1600.0,
        dt_max_s: 1.0,
    }
}

#[test]
// Tests [@ANCHOR: q65_message_symbols_copied]
// Tests [@ANCHOR: q65_channel_tones_copied]
fn the_copied_bit_is_the_low_bit_of_the_last_symbol_and_changes_only_that_symbol_and_the_checks() {
    let bits = pack77("K1ABC W9XYZ RR73").unwrap();
    let (a, b) = (
        message_symbols_copied(&bits, false),
        message_symbols_copied(&bits, true),
    );
    assert_eq!(a[..12], b[..12]);
    assert_eq!(a[12] & 1, 0);
    assert_eq!(b[12], a[12] | 1);
    assert_eq!(channel_tones_copied(&bits, false), channel_tones(&bits));
    assert_ne!(channel_tones_copied(&bits, true), channel_tones(&bits));
}

#[test]
// Tests [@ANCHOR: q65_decode_periods]
// Tests [@ANCHOR: q65_decode_symbols_spare]
fn pileup_decoding_reports_the_copied_bit_and_plain_decoding_refuses_it() {
    let msg = "K1ABC W9XYZ -15";
    let want = pack77(msg).unwrap();
    for copied in [false, true] {
        let audio = period_audio_copied(msg, copied, 1500.0, 'A', 15, 6_000, Some(-12.0), 5);
        let d = decode_periods(
            &[&audio],
            &params(15),
            &Options {
                ap: None,
                pileup: true,
            },
        );
        assert_eq!(d.len(), 1, "copied {copied}: {d:?}");
        assert_eq!(d[0].bits77, want);
        assert_eq!(d[0].copied, copied);
        let plain = decode_audio(&audio, &params(15));
        assert_eq!(plain.len(), usize::from(!copied), "plain, copied {copied}");
    }
}

#[test]
// Tests [@ANCHOR: q65_decode_periods]
// Tests [@ANCHOR: q65_symbol_likelihoods_periods]
fn averaging_four_periods_reads_what_one_cannot() {
    let msg = "CQ DX K1ABC FN42";
    let want = pack77(msg).unwrap();
    let (mut single, mut avg) = (0, 0);
    for trial in 1..=6u64 {
        let periods: Vec<Vec<f32>> = (0..4)
            .map(|k| period_audio(msg, 1500.0, 'A', 15, 6_000, Some(-23.0), trial * 1000 + k))
            .collect();
        if decode_audio(&periods[0], &params(15))
            .iter()
            .any(|d| d.bits77 == want)
        {
            single += 1;
        }
        let refs: Vec<&[f32]> = periods.iter().map(Vec::as_slice).collect();
        let d = decode_periods(
            &refs,
            &params(15),
            &Options {
                ap: None,
                pileup: false,
            },
        );
        if d.iter().any(|d| d.bits77 == want) {
            avg += 1;
        }
    }
    println!("single {single} of 6, averaged {avg} of 6");
    assert!(avg >= single + 3, "single {single}, averaged {avg}");
}

#[test]
// Tests [@ANCHOR: q65_decode_periods]
fn averaging_noise_gives_nothing_and_no_periods_give_nothing() {
    let periods: Vec<Vec<f32>> = (0..4u64)
        .map(|k| {
            let mut r = Rng(k * 31 + 7);
            (0..15 * 12_000).map(|_| (0.1 * r.gauss()) as f32).collect()
        })
        .collect();
    let refs: Vec<&[f32]> = periods.iter().map(Vec::as_slice).collect();
    let o = Options {
        ap: None,
        pileup: true,
    };
    assert!(decode_periods(&refs, &params(15), &o).is_empty());
    assert!(decode_periods(&[], &params(15), &o).is_empty());
}
