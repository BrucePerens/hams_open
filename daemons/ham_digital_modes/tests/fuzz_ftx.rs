// SPDX-License-Identifier: AGPL-3.0-or-later
//! Property tests standing in for fuzzing the FT8/FT4 entry points: arbitrary sample buffers
//! (NaN/inf included), sample rates, frequency ranges, message strings, bit frames and LLRs must
//! return Ok/None/empty without panicking, hanging or allocating in proportion to an untrusted
//! number. Bounded for CI (8 cases); a long run: `PROPTEST_CASES=2000 cargo test --test fuzz_ftx`.
#![allow(clippy::expect_used)]

use ham_digital_modes::ft8::{encode_message, synthesize_waveform, Ft8Decoder};
use ham_digital_modes::ftx::hash::{call_n58, hash_call, Hashes};
use ham_digital_modes::ftx::message::{
    pack77, pack_call28, unpack77, unpack77_with, unpack_call28,
};
use ham_digital_modes::ftx::{crc, ft4, ft4_rx, ft8_rx, ldpc};
use proptest::prelude::*;

fn config() -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8);
    ProptestConfig {
        cases,
        ..ProptestConfig::default()
    }
}

fn any_samples(max: usize) -> impl Strategy<Value = Vec<f32>> {
    proptest::collection::vec(
        prop_oneof![
            8 => -1.0f32..1.0,
            1 => any::<f32>(),
            1 => Just(f32::NAN),
            1 => Just(f32::INFINITY),
        ],
        0..max,
    )
}

/// Frequencies from sane to absurd, including non-finite and reversed.
fn any_freq() -> impl Strategy<Value = f64> {
    prop_oneof![
        6 => -100.0f64..5000.0,
        2 => any::<f64>(),
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(f64::NEG_INFINITY),
        1 => Just(1e9),
        1 => Just(-1e9),
    ]
}

/// Message text: arbitrary unicode, or callsign/grid-like tokens that reach the packers.
fn any_text() -> impl Strategy<Value = String> {
    prop_oneof![
        2 => ".*",
        4 => "[A-Z0-9/<>.+ -]{0,40}",
        2 => "(CQ|DE|QRZ|RRR|RR73|73|R|TU)? ?[A-Z0-9/]{0,8} ?[A-Z0-9/<>]{0,8} ?(R)?[-+]?[0-9]{0,3}[A-R]{0,2}[0-9]{0,2}",
    ]
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn ft8_ft4_rx_survive_any_audio_and_range(
        x in any_samples(60_000),
        lo in any_freq(),
        hi in any_freq(),
    ) {
        let _ = ft8_rx::decode(&x, lo, hi);
        let _ = ft4_rx::decode(&x, lo, hi);
    }

    #[test]
    fn ft8_ft4_rx_survive_a_long_buffer_with_a_wild_range(
        seed in any::<u32>(),
        lo in any_freq(),
        hi in any_freq(),
    ) {
        // A full slot of noise: long enough to get past the length check into the spectrogram.
        let mut s = seed | 1;
        let x: Vec<f32> = (0..190_000).map(|_| {
            s ^= s << 13; s ^= s >> 17; s ^= s << 5;
            (s as f32 / u32::MAX as f32) - 0.5
        }).collect();
        let _ = ft8_rx::decode(&x, lo, hi);
        let _ = ft4_rx::decode(&x, lo, hi);
    }

    #[test]
    fn decoder_constructors_and_decode_survive_any_arguments(
        rate in any::<u32>(),
        f_min in any::<f32>(),
        f_max in any::<f32>(),
        x in any_samples(30_000),
    ) {
        // Rates that are whole multiples of 12 kHz size a decimation filter by the rate, so
        // keep the decode itself to rates a sound card could have.
        for d in [Ft8Decoder::new(rate, f_min, f_max), Ft8Decoder::new_ft4(rate, f_min, f_max)] {
            if let Some(mut d) = d {
                if rate <= 200_000 {
                    d.feed(&x);
                    let _ = d.decode_timed();
                    d.reset();
                }
            }
        }
    }

    #[test]
    fn decoder_survives_sane_rates_with_wild_ranges(
        rate in prop_oneof![Just(8000u32), Just(11025), Just(12000), Just(16000), Just(44100), Just(48000), Just(96000)],
        f_min in -1e3f32..1e4,
        f_max in -1e3f32..1e4,
        x in any_samples(30_000),
    ) {
        if let Some(mut d) = Ft8Decoder::new(rate, f_min, f_max) {
            d.feed(&x);
            let _ = d.decode();
        }
        if let Some(mut d) = Ft8Decoder::new_ft4(rate, f_min, f_max) {
            d.feed(&x);
            let _ = d.decode();
        }
    }

    #[test]
    fn packers_survive_any_text(text in any_text()) {
        let _ = pack77(&text);
        let _ = encode_message(&text);
        let _ = ft4::tones(&text);
        let _ = pack_call28(&text);
        let _ = call_n58(&text);
        for m in [10u32, 12, 22] {
            let _ = hash_call(&text, m);
        }
        let mut h = Hashes::default();
        h.save(&text);
    }

    #[test]
    fn unpackers_survive_any_frame(bits in proptest::collection::vec(any::<u8>(), 77), n28 in any::<u32>(), n in any::<u32>()) {
        let mut b = [0u8; 77];
        b.copy_from_slice(&bits);
        let _ = unpack77(&b);
        let mut h = Hashes::default();
        let _ = unpack77_with(&b, &mut h);
        // Only 0/1 are bits, but a caller may pass a thresholded byte; mask to be representative too.
        for v in b.iter_mut() { *v &= 1; }
        let _ = unpack77(&b);
        let _ = unpack77_with(&b, &mut h);
        let _ = unpack_call28(n28);
        let _ = h.get10(n);
        let _ = h.get12(n);
        let _ = h.get22(n);
    }

    #[test]
    fn pack_unpack_round_trip_never_panics(text in "[A-Z0-9]{1,6} [A-Z0-9]{1,6} [A-R]{2}[0-9]{2}") {
        if let Some(b) = pack77(&text) {
            let _ = unpack77(&b);
            let _ = ft4::scramble(&b);
            let _ = ft4::tones_from_bits(&b);
        }
    }

    #[test]
    fn ldpc_and_crc_survive_any_llrs(
        llr in proptest::collection::vec(
            prop_oneof![8 => -30.0f32..30.0, 1 => any::<f32>(), 1 => Just(f32::NAN), 1 => Just(f32::INFINITY)],
            ldpc::N,
        ),
        max_iter in 0usize..60,
        bits in proptest::collection::vec(any::<u8>(), 91),
    ) {
        let mut l = [0.0f32; ldpc::N];
        l.copy_from_slice(&llr);
        let _ = ldpc::bp_decode(&l, max_iter);
        let mut b91 = [0u8; 91];
        b91.copy_from_slice(&bits);
        let _ = crc::crc_ok(&b91);
        let mut b77 = [0u8; 77];
        b77.copy_from_slice(&bits[..77]);
        let _ = crc::crc14(&b77);
        let _ = ldpc::encode174(&b77);
    }

    #[test]
    fn synthesis_survives_any_tones_rate_and_frequency(
        tones in proptest::collection::vec(any::<u8>(), 103),
        rate in prop_oneof![Just(0u32), Just(1), Just(7), Just(8000), Just(11025), Just(12000), Just(12001), Just(24000), Just(44100), Just(48000), 1u32..100_000],
        f0 in any_freq(),
    ) {
        // Tone values outside 0..7 (FT8) / 0..3 (FT4) are caller-supplied bytes too.
        let mut t4 = [0u8; ft4::NN];
        t4.copy_from_slice(&tones);
        let mut t8 = [0u8; 79];
        t8.copy_from_slice(&tones[..79]);
        let w = ft4::modulate_at(&t4, f0, rate);
        prop_assert!(w.len() <= 105 * 576 * (1 + rate as usize / 12_000));
        let _ = synthesize_waveform(&t8, rate.min(200_000), f0 as f32);
    }

    #[test]
    fn text_synthesis_survives_any_rate(text in any_text(), rate in prop_oneof![Just(0u32), Just(1), Just(44100), Just(48000), 0u32..100_000], f0 in any_freq()) {
        let _ = ft4::synthesize_at(&text, f0, rate);
    }
}
