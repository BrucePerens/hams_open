// SPDX-License-Identifier: LGPL-3.0-or-later
//! Property test standing in for fuzzing: no input may panic or hang the decoder.
//! Bounded for CI (16 cases); a long run: `PROPTEST_CASES=20000 cargo test --test fuzz_decoders`.

use ham_psk31::{psk31_decode_bits, Psk31Decoder};
use proptest::prelude::*;

fn config() -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16);
    ProptestConfig {
        cases,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn psk31_survives_any_audio(
        bits in proptest::collection::vec(any::<bool>(), 0..400),
        samples in proptest::collection::vec(any::<i16>(), 0..6000),
        carrier in 300.0f64..3000.0,
        rate in prop_oneof![Just(8000u32), Just(11025), Just(44100), Just(48000)],
    ) {
        let _ = psk31_decode_bits(&bits);
        let mut dec = Psk31Decoder::new(carrier, rate);
        let _ = dec.feed(&samples);
        let _ = dec.feed(&samples[..samples.len() / 2]);
    }
}
