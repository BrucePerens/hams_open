//! FT4 through the streaming decoder at the relay's 48 kHz rate.
use ham_digital_modes::{ft8::Ft8Decoder, ftx};

// Tests [@ANCHOR: ftx_ft4_synthesize_at]
// Tests [@ANCHOR: ftx_ft4_modulate_at]
// Tests [@ANCHOR: Ft8Decoder::new_ft4]
#[test]
fn ft4_48k_round_trip_through_streaming_decoder() {
    let audio = ftx::ft4::synthesize_at("CQ K1ABC FN42", 1500.0, 48_000).unwrap();
    let mut slot = vec![0.0f32; (0.5 * 48_000.0) as usize];
    slot.extend(audio.iter().map(|s| s * 0.3));
    slot.resize((7.5 * 48_000.0) as usize, 0.0);
    let mut d = Ft8Decoder::new_ft4(48_000, 200.0, 3000.0).unwrap();
    d.feed(&slot);
    let got = d.decode_timed();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, "CQ K1ABC FN42");
    assert!((got[0].2 - 1500.0).abs() < 5.0, "{got:?}");
    assert!(got[0].3.abs() < 0.2 + 0.5, "{got:?}");
}

// Tests [@ANCHOR: ftx_ft4_modulate_at]
#[test]
fn ft4_modulate_at_12k_is_modulate() {
    let t = ftx::ft4::tones("CQ K1ABC FN42").unwrap();
    assert_eq!(
        ftx::ft4::modulate_at(&t, 1000.0, 12_000),
        ftx::ft4::modulate(&t, 1000.0)
    );
}

// Tests [@ANCHOR: ftx_ft4_synthesize_at]
// Tests [@ANCHOR: ftx_ft4_modulate_at]
#[test]
fn ft4_audio_at_a_rate_that_is_not_a_multiple_of_12k_is_refused() {
    // 44.1 kHz used to give a signal with 3/3.676 of the right symbol length (wrong tone spacing and baud);
    // 8 kHz and 0 gave an empty vector that looked like a successful encode.
    let t = ftx::ft4::tones("CQ K1ABC FN42").unwrap();
    for rate in [0u32, 8_000, 44_100, 18_000] {
        assert!(
            ftx::ft4::synthesize_at("CQ K1ABC FN42", 1500.0, rate).is_none(),
            "{rate}"
        );
        assert!(ftx::ft4::modulate_at(&t, 1500.0, rate).is_empty(), "{rate}");
    }
}
