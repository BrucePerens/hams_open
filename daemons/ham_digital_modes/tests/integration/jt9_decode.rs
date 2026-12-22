// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT9 receiver tests: clean, offset, noisy, overlapping and empty audio (docs/references/JT9_SPEC.md).
use ham_digital_modes::jt9::{encode_message, waveform};
use ham_digital_modes::jt9_rx::decode_audio;
use ham_digital_modes::jt_code::{deinterleave_llr, interleave};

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
const NSPS: usize = 6912;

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

fn signal(msg: &str, f0: f64) -> Vec<f32> {
    waveform(&encode_message(msg).unwrap(), f0, NSPS)
}

#[test]
// Tests [@ANCHOR: jt_code_deinterleave_llr]
// Tests [@ANCHOR: ham_digital_modes:jt_code_interleave_map]
fn deinterleaving_soft_values_undoes_the_interleaver() {
    let bits: [u8; 206] = std::array::from_fn(|i| ((i * 7 + 3) % 11) as u8);
    let sent = interleave(&bits);
    let soft: [f32; 206] = std::array::from_fn(|i| f32::from(sent[i]));
    let back = deinterleave_llr(&soft);
    for i in 0..206 {
        assert_eq!(back[i], f32::from(bits[i]));
    }
}

#[test]
// Tests [@ANCHOR: jt9_decode_audio]
// Tests [@ANCHOR: jt9_decoded]
// Tests [@ANCHOR: ham_digital_modes:jt9_tone_energy]
// Tests [@ANCHOR: ham_digital_modes:jt9_find_candidates]
// Tests [@ANCHOR: ham_digital_modes:jt9_soft_bits]
fn a_clean_signal_decodes_at_any_offset_and_frequency() {
    let sig = signal("K1ABC W9XYZ EN34", 1270.0);
    for (off, f0) in [(12_000usize, 1270.0), (31_234, 1270.0)] {
        let audio = channel(&[(&sig, off)], sig.len() + off + 12_000, 40.0, 3);
        let d = decode_audio(&audio, FS, NSPS, 1000.0, 1600.0, 3.0);
        assert_eq!(d.len(), 1, "offset {off}: {d:?}");
        assert_eq!(d[0].text, "K1ABC W9XYZ EN34");
        assert!(
            (d[0].frequency_hz - f0).abs() < 0.3,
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
    let sig = signal("TNX FOR QSO", 1733.3);
    let audio = channel(&[(&sig, 15_000)], sig.len() + 30_000, 40.0, 4);
    assert_eq!(
        decode_audio(&audio, FS, NSPS, 1500.0, 2000.0, 3.0)[0].text,
        "TNX FOR QSO"
    );
}

#[test]
// Tests [@ANCHOR: jt9_decode_audio]
fn decodes_in_noise_at_minus_20_and_minus_24_db() {
    let sig = signal("K1ABC W9XYZ -15", 1500.0);
    for (seed, snr) in [(1u64, -20.0), (2, -20.0), (3, -24.0), (4, -24.0)] {
        let audio = channel(&[(&sig, 14_000)], sig.len() + 30_000, snr, seed);
        let d = decode_audio(&audio, FS, NSPS, 1300.0, 1700.0, 3.0);
        assert_eq!(
            d.first().map(|x| x.text.as_str()),
            Some("K1ABC W9XYZ -15"),
            "seed {seed} at {snr}"
        );
    }
}

#[test]
// Tests [@ANCHOR: jt9_decode_audio]
fn two_signals_apart_both_decode_and_noise_alone_decodes_nothing() {
    let a = signal("K1ABC W9XYZ EN34", 1300.0);
    let b = signal("CQ N6BP DM04", 1450.0);
    let audio = channel(&[(&a, 14_000), (&b, 21_000)], a.len() + 40_000, 5.0, 8);
    let d = decode_audio(&audio, FS, NSPS, 1100.0, 1700.0, 3.0);
    let texts: Vec<&str> = d.iter().map(|x| x.text.as_str()).collect();
    assert!(
        texts.contains(&"K1ABC W9XYZ EN34") && texts.contains(&"CQ N6BP DM04"),
        "{texts:?}"
    );
    let noise = channel(&[], 60 * 12000, -50.0, 9);
    assert!(decode_audio(&noise, FS, NSPS, 300.0, 2800.0, 3.0).is_empty());
}
