// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT4 receiver tests: clean, offset, noisy, inverted-sync, wide sub-mode and empty audio (docs/references/JT4_SPEC.md).
use ham_digital_modes::jt4::{encode_message, waveform};
use ham_digital_modes::jt4_rx::decode_audio;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn uniform(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        let (a, b) = (self.uniform().max(1e-300), self.uniform());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
}

const FS: f64 = 12000.0;

/// `n` samples of noise at SNR `snr_db` in 2500 Hz for a unit-amplitude signal, with each signal mixed in at its sample offset.
fn channel(signals: &[(&[f32], usize)], n: usize, snr_db: f64, seed: u64) -> Vec<f32> {
    let mut rng = Rng(seed);
    let noise_power_2500 = 0.5 / 10f64.powf(snr_db / 10.0);
    let sigma = (noise_power_2500 * (FS / 2.0) / 2500.0).sqrt();
    let mut out: Vec<f32> = (0..n).map(|_| (rng.gauss() * sigma) as f32).collect();
    for (s, off) in signals {
        for (i, &v) in s.iter().enumerate() {
            if off + i < n {
                out[off + i] += v;
            }
        }
    }
    out
}

fn signal(msg: &str, f0: f64, m: f64) -> Vec<f32> {
    waveform(&encode_message(msg).unwrap(), f0, m)
}

#[test]
// Tests [@ANCHOR: jt4_decode_audio]
// Tests [@ANCHOR: jt4_decoded]
// Tests [@ANCHOR: ham_digital_modes:jt4_tone_energy]
// Tests [@ANCHOR: ham_digital_modes:jt4_symbol_energies]
// Tests [@ANCHOR: ham_digital_modes:jt4_sync_score]
// Tests [@ANCHOR: ham_digital_modes:jt4_find_candidates]
fn a_clean_signal_decodes_at_any_offset_and_frequency() {
    let sig = signal("K1ABC W9XYZ EN34", 1270.0, 1.0);
    for off in [12_000usize, 31_234] {
        let audio = channel(&[(&sig, off)], sig.len() + off + 12_000, 40.0, 3);
        let d = decode_audio(&audio, FS, 1.0, 1100.0, 1500.0, 3.0);
        assert_eq!(d.len(), 1, "offset {off}: {d:?}");
        assert_eq!(d[0].text, "K1ABC W9XYZ EN34");
        assert!(!d[0].inverted_sync);
        assert!(
            (d[0].frequency_hz - 1270.0).abs() < 0.8,
            "{}",
            d[0].frequency_hz
        );
        assert!(
            (d[0].start_s - off as f64 / FS).abs() < 0.05,
            "{} vs {}",
            d[0].start_s,
            off as f64 / FS
        );
    }
}

#[test]
// Tests [@ANCHOR: jt4_decode_audio]
fn an_inverted_sync_message_and_a_wide_sub_mode_decode() {
    let sig = signal("K1ABC W9XYZ -15", 1300.0, 1.0);
    let audio = channel(&[(&sig, 14_000)], sig.len() + 30_000, 10.0, 4);
    let d = decode_audio(&audio, FS, 1.0, 1150.0, 1450.0, 3.0);
    assert_eq!(d[0].text, "K1ABC W9XYZ -15");
    assert!(d[0].inverted_sync);
    // sub-mode C: four times the spacing
    let sig = signal("CQ N6BP DM04", 1000.0, 4.0);
    let audio = channel(&[(&sig, 14_000)], sig.len() + 30_000, 10.0, 5);
    assert_eq!(
        decode_audio(&audio, FS, 4.0, 850.0, 1150.0, 3.0)[0].text,
        "CQ N6BP DM04"
    );
}

#[test]
// Tests [@ANCHOR: jt4_decode_audio]
fn decodes_in_noise_at_minus_15_to_minus_22_db() {
    let sig = signal("K1ABC W9XYZ EN34", 1500.0, 1.0);
    for (seed, snr) in [
        (1u64, -15.0),
        (2, -15.0),
        (3, -20.0),
        (51, -22.0),
        (52, -22.0),
    ] {
        let audio = channel(&[(&sig, 14_000)], sig.len() + 30_000, snr, seed);
        let d = decode_audio(&audio, FS, 1.0, 1300.0, 1700.0, 3.0);
        assert_eq!(
            d.first().map(|x| x.text.as_str()),
            Some("K1ABC W9XYZ EN34"),
            "seed {seed} at {snr}"
        );
    }
}

#[test]
// Tests [@ANCHOR: jt4_decode_audio]
fn noise_alone_decodes_nothing() {
    let noise = channel(&[], 60 * 12000, -50.0, 9);
    assert!(decode_audio(&noise, FS, 1.0, 300.0, 2500.0, 3.0).is_empty());
}

#[test]
// Tests [@ANCHOR: jt4_decode_audio]
fn every_sub_mode_decodes_in_noise() {
    for (i, m) in [1.0, 2.0, 4.0, 9.0, 18.0, 36.0, 72.0]
        .into_iter()
        .enumerate()
    {
        let sig = signal("K1ABC W9XYZ EN34", 700.0, m);
        let audio = channel(&[(&sig, 14_000)], sig.len() + 30_000, -15.0, 20 + i as u64);
        let d = decode_audio(&audio, FS, m, 550.0, 850.0, 3.0);
        assert_eq!(
            d.first().map(|x| x.text.as_str()),
            Some("K1ABC W9XYZ EN34"),
            "sub-mode spacing {m}"
        );
        assert!(
            (d[0].frequency_hz - 700.0).abs() < 1.5,
            "spacing {m}: {}",
            d[0].frequency_hz
        );
    }
}
