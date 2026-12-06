// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY decoder tests: our own encoder's audio through the decoder, clean and noisy, offset in
//! time and frequency, several signals at once.
use ham_digital_modes::jtty::{self, decode::decode};

struct Rng(u64);
impl Rng {
    fn gauss(&mut self) -> f64 {
        let mut u = || {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 + 1.0) / (1u64 << 53) as f64
        };
        (-2.0 * u().ln()).sqrt() * (2.0 * std::f64::consts::PI * u()).cos()
    }
}

/// Place `sig` at `lead` samples into `total` samples and add white noise so that the SNR in a
/// 2500 Hz bandwidth is `snr_db` (WSJT convention).
fn channel(sig: &[f32], lead: usize, total: usize, snr_db: f64, seed: u64) -> Vec<f32> {
    let mut rng = Rng(seed);
    let p_sig = sig.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / sig.len() as f64;
    let sigma2 = p_sig / 10f64.powf(snr_db / 10.0) * 6000.0 / 2500.0;
    let sigma = sigma2.sqrt();
    let mut y: Vec<f32> = (0..total).map(|_| (sigma * rng.gauss()) as f32).collect();
    for (i, s) in sig.iter().enumerate() {
        if lead + i < total {
            y[lead + i] += *s;
        }
    }
    y
}

#[test]
// Tests [@ANCHOR: jtty_decode]
// Tests [@ANCHOR: jtty_decode_frames]
// Tests [@ANCHOR: jtty_decode_frame_at]
// Tests [@ANCHOR: jtty_tbcc_decode]
// Tests [@ANCHOR: jtty_tone_power]
// Tests [@ANCHOR: jtty_symbol_powers]
// Tests [@ANCHOR: jtty_sync_quality]
// Tests [@ANCHOR: jtty_tone_for]
// Tests [@ANCHOR: jtty_coarse_candidates]
// Tests [@ANCHOR: jtty_refine]
fn clean_signal_decodes_at_any_offset() {
    for (lead, f0) in [(0usize, 1500.0), (5000, 1234.5), (13_777, 2210.0)] {
        let sig = jtty::synthesize("CQ K1ABC CQ", f0).unwrap();
        let y = channel(&sig, lead, 12_000 * 8, 40.0, 1);
        let d = decode(&y, 200.0, 2800.0);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].text, "CQ K1ABC CQ");
        assert!(d[0].complete);
        assert!((d[0].freq - f0).abs() < 1.0, "{} vs {f0}", d[0].freq);
        assert!((d[0].start - lead as f64 / 12000.0).abs() < 0.01);
    }
}

#[test]
// Tests [@ANCHOR: jtty_group_messages]
fn multi_frame_message_is_joined() {
    let text = "WB9XYZ 599 123 HELLO WORLD";
    let sig = jtty::synthesize(text, 1800.0).unwrap();
    let y = channel(&sig, 6000, 12_000 * 20, 40.0, 2);
    let d = decode(&y, 200.0, 2800.0);
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].text, text);
    assert!(d[0].frames >= 4);
}

#[test]
fn weak_signals_decode() {
    let mut ok = 0;
    for seed in 0..6u64 {
        let sig = jtty::synthesize("TU NOW JA6DEF 599 123", 1500.0).unwrap();
        let y = channel(&sig, 9000, 12_000 * 12, -8.0, 10 + seed);
        let d = decode(&y, 200.0, 2800.0);
        if d.iter().any(|m| m.text == "TU NOW JA6DEF 599 123") {
            ok += 1;
        }
    }
    assert!(ok >= 5, "only {ok}/6 decoded at -8 dB");
}

#[test]
fn two_signals_decode_together() {
    let a = jtty::synthesize("CQ K1ABC CQ", 900.0).unwrap();
    let b = jtty::synthesize("WB9XYZ", 1700.0).unwrap();
    let mut y = channel(&a, 3000, 12_000 * 10, 20.0, 3);
    for (i, s) in b.iter().enumerate() {
        y[12_000 + i] += *s;
    }
    let d = decode(&y, 200.0, 2800.0);
    let texts: Vec<&str> = d.iter().map(|m| m.text.as_str()).collect();
    assert!(
        texts.contains(&"CQ K1ABC CQ") && texts.contains(&"WB9XYZ"),
        "{texts:?}"
    );
}

#[test]
fn noise_alone_decodes_nothing() {
    for seed in 0..12 {
        let mut rng = Rng(99 + seed);
        let y: Vec<f32> = (0..12_000 * 20).map(|_| rng.gauss() as f32).collect();
        assert!(
            decode(&y, 200.0, 2800.0).is_empty(),
            "false decode, seed {seed}"
        );
    }
    assert!(decode(&[], 200.0, 2800.0).is_empty());
    let mut rng = Rng(5);
    let y: Vec<f32> = (0..12_000 * 3).map(|_| rng.gauss() as f32).collect();
    assert!(decode(&y[..1000], 200.0, 2800.0).is_empty());
}

#[test]
fn each_signal_decodes_once() {
    let sig = jtty::synthesize("CQ K1ABC CQ", 1500.0).unwrap();
    let y = channel(&sig, 9000, 12_000 * 8, -8.0, 77);
    assert_eq!(decode(&y, 200.0, 2800.0).len(), 1);
}
