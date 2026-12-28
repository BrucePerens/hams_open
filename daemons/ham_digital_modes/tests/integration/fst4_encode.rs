// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4/FST4W encoder tests against WSJT-X's own output (the oracle, see tools/fst4_oracle): the 160 channel tones for each golden
//! message, the FST4W 50-bit message, and the audio the tones make.
use super::fst4_golden::golden;
use ham_digital_modes::fst4;

#[test]
// Tests [@ANCHOR: fst4_tones_from_codeword]
// Tests [@ANCHOR: fst4_tones_from_bits]
// Tests [@ANCHOR: fst4_tones]
// Tests [@ANCHOR: fst4_pack_wspr]
// Tests [@ANCHOR: fst4_tones_wspr_from_bits]
// Tests [@ANCHOR: fst4_tones_wspr]
fn tones_match_wsjtx() {
    for e in &golden() {
        if e.wspr {
            let bits = fst4::pack_wspr(&e.msg).unwrap_or_else(|| panic!("{}", e.msg));
            assert_eq!(&bits[..], &e.info[..50], "{}", e.msg);
            assert_eq!(
                fst4::tones_wspr_from_bits(&bits).to_vec(),
                e.tones,
                "{}",
                e.msg
            );
            assert_eq!(
                fst4::tones_wspr(&e.msg).unwrap().to_vec(),
                e.tones,
                "{}",
                e.msg
            );
        } else {
            let t = fst4::tones(&e.msg).unwrap_or_else(|| panic!("{}", e.msg));
            assert_eq!(t.to_vec(), e.tones, "{}", e.msg);
            let bits = ham_digital_modes::ftx::pack77(&e.msg).unwrap();
            assert_eq!(fst4::tones_from_bits(&bits).to_vec(), e.tones, "{}", e.msg);
            let cw: [u8; 240] = e.cw.clone().try_into().unwrap();
            assert_eq!(
                fst4::tones_from_codeword(&cw).to_vec(),
                e.tones,
                "{}",
                e.msg
            );
        }
    }
}

#[test]
// Tests [@ANCHOR: fst4_unpack_wspr]
fn wspr_messages_round_trip_and_bad_ones_are_refused() {
    for e in golden().iter().filter(|e| e.wspr) {
        let bits = fst4::pack_wspr(&e.msg).unwrap();
        assert_eq!(fst4::unpack_wspr(&bits).as_deref(), Some(e.msg.as_str()));
    }
    // Power must be one WSPR can send; the grid four characters; the call a standard one.
    assert!(fst4::pack_wspr("K1ABC FN42 38").is_none());
    assert!(fst4::pack_wspr("K1ABC FN42 61").is_none());
    assert!(fst4::pack_wspr("K1ABC FN42").is_none());
    assert!(fst4::pack_wspr("K1ABC FN42AB 37").is_none());
    assert!(fst4::pack_wspr("not a call FN42 37").is_none());
    assert!(fst4::pack_wspr("CQ FN42 37").is_none());
    // Nonzero spare bits, a grid outside the table or a power index above 18 are not messages.
    let mut bits = fst4::pack_wspr("K1ABC FN42 37").unwrap();
    bits[49] = 1;
    assert!(fst4::unpack_wspr(&bits).is_none());
    let mut bits = fst4::pack_wspr("K1ABC FN42 37").unwrap();
    bits[43..48].copy_from_slice(&[1, 1, 1, 1, 1]);
    assert!(fst4::unpack_wspr(&bits).is_none());
}

#[test]
// Tests [@ANCHOR: fst4_symbol_samples]
fn symbol_lengths_by_period() {
    for (t, n) in [
        (15, 720),
        (30, 1680),
        (60, 3888),
        (120, 8200),
        (300, 21504),
        (900, 66560),
        (1800, 134400),
    ] {
        assert_eq!(fst4::symbol_samples(t), Some(n), "{t}");
    }
    assert_eq!(fst4::symbol_samples(10), None);
    assert_eq!(fst4::symbol_samples(0), None);
}

#[test]
// Tests [@ANCHOR: fst4_pulse]
// Tests [@ANCHOR: fst4_modulate]
fn audio_matches_wsjtx_simulator() {
    let raw = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fst4_data/fst4_15s_k1abc_w9xyz_en34_f1500.i16"
    ))
    .unwrap();
    let want: Vec<f64> = raw
        .chunks(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f64 / 32767.0)
        .collect();
    let tones = fst4::tones("K1ABC W9XYZ EN34").unwrap();
    let got = fst4::modulate(&tones, 720, 1500.0);
    assert_eq!(got.len(), want.len());
    let peak = got.iter().fold(0f32, |a, &x| a.max(x.abs())) as f64;
    let (mut worst, mut sq) = (0f64, 0f64);
    for (g, w) in got.iter().zip(&want) {
        let d = *g as f64 / peak - w;
        worst = worst.max(d.abs());
        sq += d * d;
    }
    let rms = (sq / want.len() as f64).sqrt();
    assert!(worst < 2e-3 && rms < 5e-4, "worst {worst} rms {rms}");
}

#[test]
// Tests [@ANCHOR: fst4_transmission]
fn transmission_fills_the_period_and_starts_after_the_lead_in() {
    let tones = fst4::tones("CQ K1ABC FN42").unwrap();
    for (period, lead) in [(15u32, 6000usize), (30, 12000), (60, 12000)] {
        let a = fst4::transmission(&tones, period, 1000.0).unwrap();
        let nsps = fst4::symbol_samples(period).unwrap();
        assert_eq!(a.len(), period as usize * 12000);
        assert!(a[..lead].iter().all(|&x| x == 0.0), "{period}");
        assert!(
            a[lead + 10 * nsps..lead + 11 * nsps]
                .iter()
                .any(|&x| x.abs() > 0.5),
            "{period}"
        );
        assert!(a[lead + 160 * nsps..].iter().all(|&x| x == 0.0), "{period}");
    }
    assert!(fst4::transmission(&tones, 45, 1000.0).is_none());
}
