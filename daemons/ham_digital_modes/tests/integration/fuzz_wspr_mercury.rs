// SPDX-License-Identifier: AGPL-3.0-or-later
//! Property tests standing in for fuzzing the WSPR and Mercury entry points that take caller
//! input: arbitrary decoded words, messages, sample buffers, rates, search ranges, and byte
//! frames must return Some/None/Err/empty without panicking or hanging. Bounded for CI (8 cases);
//! a long run: `PROPTEST_CASES=2000 cargo test --test integration fuzz_wspr_mercury::`.
#![allow(clippy::expect_used)]

use ham_digital_modes::mercury::{connect, mfsk};
use ham_digital_modes::wspr::{unpack_wspr_message, wspr_encode_audio, wspr_encode_symbols};
use ham_digital_modes::wspr_sync::{
    decimate_4x_box_average, required_window_samples, sync_search_and_decode_message,
};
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

fn any_freq() -> impl Strategy<Value = f64> {
    prop_oneof![
        6 => -100.0f64..5000.0,
        2 => any::<f64>(),
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(f64::NEG_INFINITY),
    ]
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn wspr_unpack_survives_any_word(w in any::<u128>()) {
        let _ = unpack_wspr_message(w);
    }

    #[test]
    fn wspr_encode_survives_any_message(
        call in "[A-Z0-9/<> ]{0,12}", grid in "[A-Z0-9a-z ]{0,6}", power in any::<i32>(),
        text in ".*", base in any_freq(), rate in prop_oneof![Just(0u32), Just(1), Just(8000), Just(12000), 0u32..50_000],
    ) {
        let _ = wspr_encode_symbols(&call, &grid, power);
        let _ = wspr_encode_symbols(&text, &text, power);
        let _ = wspr_encode_audio(&call, &grid, power, base, rate);
    }

    #[test]
    fn wspr_sync_helpers_survive_any_rate_and_samples(
        samples in proptest::collection::vec(any::<i16>(), 0..5000),
        rate in 0u32..200_000,
    ) {
        let _ = decimate_4x_box_average(&samples);
        let _ = required_window_samples(rate);
    }

    #[test]
    fn wspr_search_survives_any_buffer_and_range(
        samples in proptest::collection::vec(any::<i16>(), 0..40_000),
        rate in prop_oneof![Just(0u32), Just(1), Just(6000), Just(8000), Just(12000), Just(48000), 0u32..100_000],
        lo in any_freq(), hi in any_freq(),
        max_start in prop_oneof![Just(0usize), Just(usize::MAX), 0usize..100_000],
        min_sync in any_freq(), cycles in 0u64..2000, min_metric in any_freq(),
    ) {
        let _ = sync_search_and_decode_message(&samples, rate, lo, hi, max_start, min_sync, cycles, min_metric);
    }

    #[test]
    fn mercury_connect_parse_survives_any_frame(f in proptest::collection::vec(any::<u8>(), 0..64)) {
        let _ = connect::parse(&f);
        let _ = connect::parse_any_minor(&f);
    }

    #[test]
    fn mercury_arith_decode_survives_any_bytes_and_length(
        data in proptest::collection::vec(any::<u8>(), 0..64),
        max_chars in prop_oneof![Just(0usize), Just(usize::MAX), 0usize..64],
    ) {
        let _ = connect::arith_decode(&data, max_chars);
    }

    #[test]
    fn mercury_mfsk_frames_survive_any_bytes(
        payload in proptest::collection::vec(any::<u8>(), 0..300),
        seed in any::<u16>(),
        samples in proptest::collection::vec(any::<i16>(), 0..20_000),
    ) {
        let f = mfsk::make_frame(&payload, seed);
        prop_assert!(mfsk::frame_ok(&f, seed));
        let _ = mfsk::frame_ok(&payload, seed);
        let _ = mfsk::demodulate(&samples, seed, true);
        let _ = mfsk::demodulate(&samples, seed, false);
    }
}
