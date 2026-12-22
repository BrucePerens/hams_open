// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 decoder: belief propagation on the code (against the code words WSJT-X's own encoder gives), the likelihoods, and whole-audio
//! round trips with noise, time and frequency offset (docs/references/Q65_SPEC.md section 8).
use super::q65_common::{period_audio, Rng};
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{
    decode_audio, decode_symbols, symbol_likelihoods, symbols_to_bits, Dist, SearchParams,
};
use ham_digital_modes::q65::rx::symbol_powers;
use ham_digital_modes::q65::{encode, message_symbols};

fn golden() -> Vec<([u8; 13], Vec<u8>)> {
    include_str!("../fixtures/q65/codewords.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (a, b) = l.split_once('|').unwrap();
            let p =
                |s: &str| -> Vec<u8> { s.split_whitespace().map(|v| v.parse().unwrap()).collect() };
            (p(a).try_into().unwrap(), p(b))
        })
        .collect()
}

/// Likelihoods that put `peak` on each symbol's value and spread the rest.
fn peaked(code: &[u8], peak: f64) -> [Dist; 63] {
    let mut l = [[1.0; 64]; 63];
    for (s, &v) in code.iter().enumerate() {
        l[s][usize::from(v)] = peak;
    }
    l
}

#[test]
// Tests [@ANCHOR: q65_decode_symbols]
// Tests [@ANCHOR: ham_digital_modes:q65_log_table]
// Tests [@ANCHOR: ham_digital_modes:q65_gf_mul]
// Tests [@ANCHOR: ham_digital_modes:q65_wht]
// Tests [@ANCHOR: ham_digital_modes:q65_xor_conv]
// Tests [@ANCHOR: ham_digital_modes:q65_normalise]
// Tests [@ANCHOR: ham_digital_modes:q65_times]
// Tests [@ANCHOR: ham_digital_modes:q65_scaled]
// Tests [@ANCHOR: ham_digital_modes:q65_argmax]
fn the_decoder_recovers_every_oracle_code_word() {
    for (msg, code) in golden() {
        assert_eq!(
            decode_symbols(&peaked(&code, 1000.0), 30),
            Some(msg),
            "message {msg:?}"
        );
    }
}

#[test]
// Tests [@ANCHOR: q65_decode_symbols]
fn the_decoder_corrects_wrong_symbols_and_weak_evidence() {
    let mut rng = Rng(77);
    for (msg, code) in golden().into_iter().skip(2).take(8) {
        let mut l = peaked(&code, 6.0);
        // Ten symbols point at a wrong value (as strongly as the right ones elsewhere).
        for _ in 0..10 {
            let s = (rng.next() * 63.0) as usize;
            l[s] = [1.0; 64];
            l[s][(usize::from(code[s]) + 1 + (rng.next() * 62.0) as usize) % 64] = 6.0;
        }
        assert_eq!(decode_symbols(&l, 60), Some(msg), "message {msg:?}");
    }
}

#[test]
// Tests [@ANCHOR: q65_decode_symbols]
fn the_decoder_gives_nothing_for_evidence_that_is_no_code_word() {
    let mut rng = Rng(5);
    for _ in 0..5 {
        let mut l = [[1.0; 64]; 63];
        for row in l.iter_mut() {
            row[(rng.next() * 64.0) as usize] = 20.0;
        }
        assert_eq!(decode_symbols(&l, 30), None);
    }
}

#[test]
// Tests [@ANCHOR: q65_symbols_to_bits]
fn the_bits_come_back_from_the_symbols() {
    for text in ["CQ K6BP CM87", "K1ABC W9XYZ -12", "W9XYZ K1ABC R-09"] {
        let bits = pack77(text).unwrap();
        assert_eq!(symbols_to_bits(&message_symbols(&bits)), bits, "{text}");
    }
}

#[test]
// Tests [@ANCHOR: q65_symbol_likelihoods]
// Tests [@ANCHOR: ham_digital_modes:q65_log_i0]
fn likelihoods_favour_the_tone_that_was_sent_and_need_85_symbols_and_a_signal() {
    let text = "CQ K6BP CM87";
    let audio = period_audio(text, 1000.0, 'A', 15, 6000, Some(-10.0), 3);
    let p = symbol_powers(&audio, 6000, 1000.0, 'A', 15).unwrap();
    let like = symbol_likelihoods(&p).unwrap();
    let code = encode(&message_symbols(&pack77(text).unwrap()));
    for s in 0..63 {
        let top = (0..64)
            .max_by(|&a, &b| like[s][a].total_cmp(&like[s][b]))
            .unwrap();
        assert_eq!(top as u8, code[s], "symbol {s}");
    }
    assert!(symbol_likelihoods(&p[..84]).is_none());
    assert!(symbol_likelihoods(&vec![[1.0f32; 65]; 85]).is_none());
}

fn params(period_s: u32, submode: char) -> SearchParams {
    SearchParams {
        period_s,
        submode,
        f_min_hz: 300.0,
        f_max_hz: 2700.0,
        dt_max_s: 1.0,
    }
}

#[test]
// Tests [@ANCHOR: q65_decode_audio]
fn a_clean_transmission_round_trips() {
    let text = "CQ K6BP CM87";
    let audio = period_audio(text, 1500.0, 'A', 15, 6000, None, 1);
    let d = decode_audio(&audio, &params(15, 'A'));
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].bits77, pack77(text).unwrap());
    assert!((d[0].f0_hz - 1500.0).abs() < 1.0 && d[0].dt_s.abs() < 0.02);
}

#[test]
// Tests [@ANCHOR: q65_decode_audio]
fn offsets_in_time_and_frequency_and_every_sub_mode_decode_in_noise() {
    for (text, f0, late, sub, snr) in [
        ("CQ K6BP CM87", 1234.7, 3240usize, 'A', -12.0),
        ("K1ABC W9XYZ -12", 2101.3, 0, 'B', -12.0),
        ("W9XYZ K1ABC R-09", 640.9, 7000, 'C', -12.0),
        ("CQ DX K6BP CM87", 1800.0, 1500, 'D', -12.0),
        ("K6BP K1ABC RR73", 900.5, 4000, 'E', -12.0),
    ] {
        let audio = period_audio(text, f0, sub, 15, 6000 + late, Some(snr), 11);
        let d = decode_audio(&audio, &params(15, sub));
        let hit = d.iter().find(|x| x.bits77 == pack77(text).unwrap());
        let hit = hit.unwrap_or_else(|| panic!("{text} sub-mode {sub}: {d:?}"));
        assert!((hit.f0_hz - f0).abs() < 1.5, "f0 {} vs {f0}", hit.f0_hz);
        assert!(
            (hit.dt_s - late as f64 / 12000.0).abs() < 0.02,
            "dt {}",
            hit.dt_s
        );
    }
}

#[test]
// Tests [@ANCHOR: q65_decode_audio]
// Tests [@ANCHOR: ham_digital_modes:q65_tones_present]
fn plain_noise_decodes_to_nothing() {
    let audio = period_audio("CQ K6BP CM87", 1500.0, 'A', 15, 6000, Some(-60.0), 4);
    let mut rng = Rng(99);
    let noise: Vec<f32> = audio.iter().map(|_| (0.1 * rng.gauss()) as f32).collect();
    assert!(decode_audio(&noise, &params(15, 'A')).is_empty());
}

#[test]
// Tests [@ANCHOR: q65_decode_audio]
fn two_transmissions_in_one_period_both_decode() {
    let (a, b) = ("CQ K6BP CM87", "K1ABC W9XYZ -12");
    let mut audio = period_audio(a, 800.0, 'A', 15, 6000, None, 1);
    for (x, y) in audio
        .iter_mut()
        .zip(period_audio(b, 1900.0, 'A', 15, 6600, None, 1))
    {
        *x += y;
    }
    let d = decode_audio(&audio, &params(15, 'A'));
    assert!(d.iter().any(|x| x.bits77 == pack77(a).unwrap()), "{d:?}");
    assert!(d.iter().any(|x| x.bits77 == pack77(b).unwrap()), "{d:?}");
}

#[test]
// Tests [@ANCHOR: q65_decode_audio]
fn the_threshold_is_near_minus_21_db_and_weaker_signals_give_no_wrong_message() {
    let text = "CQ K6BP CM87";
    let truth = pack77(text).unwrap();
    let (mut at_20, mut wrong) = (0, 0);
    for seed in 1..=12u64 {
        let d = decode_audio(
            &period_audio(text, 1234.7, 'A', 15, 7200, Some(-20.0), seed * 7919),
            &params(15, 'A'),
        );
        at_20 += usize::from(d.iter().any(|x| x.bits77 == truth));
        // Far below the threshold: nothing, and never a different message.
        let d = decode_audio(
            &period_audio(text, 1234.7, 'A', 15, 7200, Some(-28.0), seed * 104729),
            &params(15, 'A'),
        );
        wrong += d.iter().filter(|x| x.bits77 != truth).count();
    }
    assert!(at_20 >= 10, "decoded {at_20}/12 at -20 dB");
    assert_eq!(wrong, 0);
}
