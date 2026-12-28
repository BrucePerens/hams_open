// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 a priori (AP) decoding: the known-bit masks against WSJT-X's own (fixture from tools/q65_oracle/q65_ap_vectors), the effect of a
//! mask on likelihoods, and decoding weak signals that the plain decoder misses.
use super::q65_common::period_audio;
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::ap::{ap_masks, apply_ap, ApContext};
use ham_digital_modes::q65::decode::{decode_audio, decode_audio_ap, SearchParams};

#[test]
// Tests [@ANCHOR: q65_ap_masks]
fn masks_match_wsjtx() {
    let text = include_str!("../fixtures/q65/ap_masks.txt");
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let mut cases = 0;
    while let Some(head) = lines.next() {
        let f: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(f[0], "case");
        let ctx = ApContext {
            mycall: f[1].to_string(),
            hiscall: Some(f[2].to_string()),
            pileup: f[3] == "1",
            cq_only: false,
        };
        let got = ap_masks(&ctx);
        for _ in 0..6 {
            let l: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
            let ty: u8 = l[0].parse().unwrap();
            let m = got
                .iter()
                .find(|(t, _)| *t == ty)
                .unwrap_or_else(|| panic!("{head}: no type {ty}"));
            for i in 0..78 {
                let want_mask = l[1].as_bytes()[i] == b'1';
                assert_eq!(m.1.mask[i], want_mask, "{head} type {ty} mask bit {i}");
                if want_mask {
                    assert_eq!(
                        m.1.bits[i],
                        l[2].as_bytes()[i] - b'0',
                        "{head} type {ty} bit {i}"
                    );
                }
            }
        }
        cases += 1;
    }
    assert_eq!(cases, 3);
}

#[test]
// Tests [@ANCHOR: q65_ap_masks]
fn masks_need_a_standard_mycall_and_cq_only_gives_type_one() {
    let mut ctx = ApContext {
        mycall: "K1ABC".into(),
        hiscall: None,
        pileup: false,
        cq_only: false,
    };
    let types: Vec<u8> = ap_masks(&ctx).iter().map(|m| m.0).collect();
    assert_eq!(types, vec![1, 2], "no hiscall: types 1 and 2 only");
    ctx.cq_only = true;
    let types: Vec<u8> = ap_masks(&ctx).iter().map(|m| m.0).collect();
    assert_eq!(types, vec![1]);
    ctx.mycall = "not a call".into();
    ctx.cq_only = false;
    let types: Vec<u8> = ap_masks(&ctx).iter().map(|m| m.0).collect();
    assert_eq!(types, vec![1], "a call that does not pack leaves only CQ");
}

#[test]
// Tests [@ANCHOR: q65_apply_ap]
fn a_mask_zeroes_only_the_values_it_forbids() {
    let ctx = ApContext {
        mycall: "K1ABC".into(),
        hiscall: Some("W9XYZ".into()),
        pileup: false,
        cq_only: false,
    };
    let (_, m) = ap_masks(&ctx).into_iter().find(|(t, _)| *t == 3).unwrap();
    let like = [[1.0f64; 64]; 63];
    let out = apply_ap(&like, &m);
    // Symbol 0 is fully known, so one value survives. The last message symbol covers bits 72 to 77 (zero-based): only 72 and 73 are
    // free (the grid's last two bits), so four values survive.
    assert_eq!(out[0].iter().filter(|&&p| p > 0.0).count(), 1);
    let bits = pack77("K1ABC W9XYZ RRR").unwrap();
    let want = (0..6).fold(0usize, |a, i| (a << 1) | usize::from(bits[i]));
    assert!(out[0][want] > 0.0);
    assert_eq!(out[12].iter().filter(|&&p| p > 0.0).count(), 4);
    assert!(
        out[20].iter().all(|&p| p == 1.0),
        "check symbols are untouched"
    );
}

#[test]
// Tests [@ANCHOR: q65_decode_audio_ap]
fn ap_decodes_signals_the_plain_decoder_misses() {
    let msg = "K1ABC W9XYZ RR73";
    let want = pack77(msg).unwrap();
    let ctx = ApContext {
        mycall: "K1ABC".into(),
        hiscall: Some("W9XYZ".into()),
        pileup: false,
        cq_only: false,
    };
    let p = SearchParams {
        period_s: 15,
        submode: 'A',
        f_min_hz: 1400.0,
        f_max_hz: 1600.0,
        dt_max_s: 1.0,
    };
    let (mut plain, mut ap) = (0, 0);
    for seed in 1..=10u64 {
        let audio = period_audio(msg, 1500.0, 'A', 15, 6_000, Some(-23.5), seed * 104729);
        if decode_audio(&audio, &p).iter().any(|d| d.bits77 == want) {
            plain += 1;
        }
        if decode_audio_ap(&audio, &p, &ctx)
            .iter()
            .any(|d| d.bits77 == want)
        {
            ap += 1;
        }
    }
    println!("plain {plain} of 10, AP {ap} of 10");
    assert!(ap >= plain + 3, "plain {plain}, AP {ap}");
}

#[test]
// Tests [@ANCHOR: q65_decode_audio_ap]
fn ap_makes_no_message_out_of_plain_noise() {
    let ctx = ApContext {
        mycall: "K1ABC".into(),
        hiscall: Some("W9XYZ".into()),
        pileup: false,
        cq_only: false,
    };
    let p = SearchParams {
        period_s: 15,
        submode: 'A',
        f_min_hz: 1000.0,
        f_max_hz: 2000.0,
        dt_max_s: 1.0,
    };
    for seed in 1..=6u64 {
        let mut r = super::q65_common::Rng(seed * 7717);
        let audio: Vec<f32> = (0..15 * 12_000).map(|_| (0.1 * r.gauss()) as f32).collect();
        assert!(decode_audio_ap(&audio, &p, &ctx).is_empty(), "seed {seed}");
    }
}
