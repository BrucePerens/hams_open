// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT65 decoder tests: Reed-Solomon correction limits, message unpacking against the encoder, and the receiver on clean, noisy,
//! offset, flagged, overlapping and empty audio (docs/references/JT65_SPEC.md).
use ham_digital_modes::jt65::{
    decode_audio, encode_message, pack_message, rs_decode, rs_encode, unpack_message, waveform,
    BAUD,
};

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

/// `n` seconds of noise at SNR `snr_db` in 2500 Hz for a unit-amplitude signal, with each signal mixed in at its sample offset.
fn channel(signals: &[(&[f32], usize)], n: usize, fs: f64, snr_db: f64, seed: u64) -> Vec<f32> {
    let mut rng = Rng(seed);
    let signal_power = 0.5;
    let noise_power_2500 = signal_power / 10f64.powf(snr_db / 10.0);
    let sigma = (noise_power_2500 * (fs / 2.0) / 2500.0).sqrt();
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

const FS: f64 = 12000.0;

fn signal(msg: &str, f0: f64) -> Vec<f32> {
    waveform(&encode_message(msg).unwrap(), f0, 1.0, FS)
}

#[test]
// Tests [@ANCHOR: jt65_rs_decode]
// Tests [@ANCHOR: ham_digital_modes:jt65_gf_div]
// Tests [@ANCHOR: ham_digital_modes:jt65_poly_mul]
// Tests [@ANCHOR: ham_digital_modes:jt65_syndromes]
fn corrects_up_to_25_wrong_symbols_and_refuses_26_or_more() {
    let msg = [5u8, 63, 0, 17, 33, 2, 41, 9, 12, 60, 1, 30];
    let word = rs_encode(&msg);
    let mut rng = Rng(7);
    for errors in [1usize, 5, 13, 25] {
        let mut bad = word;
        let mut hit = std::collections::BTreeSet::new();
        while hit.len() < errors {
            hit.insert((rng.next() % 63) as usize);
        }
        for &p in &hit {
            bad[p] ^= 1 + (rng.next() % 63) as u8;
        }
        let (fixed, n) = rs_decode(&bad, &[]).unwrap_or_else(|| panic!("{errors} errors"));
        assert_eq!(fixed, word);
        assert_eq!(n, errors);
    }
    let mut bad = word;
    for p in 0..40 {
        bad[p] ^= 1 + (rng.next() % 63) as u8;
    }
    assert!(rs_decode(&bad, &[]).is_none());
}

#[test]
// Tests [@ANCHOR: jt65_rs_decode]
// Tests [@ANCHOR: ham_digital_modes:jt65_berlekamp_massey]
fn erasures_cost_half_of_what_errors_cost() {
    let msg = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let word = rs_encode(&msg);
    // 51 erasures and nothing else
    let mut bad = word;
    let all: Vec<usize> = (0..51).collect();
    for &p in &all {
        bad[p] = 0;
    }
    assert_eq!(rs_decode(&bad, &all).unwrap().0, word);
    // 31 erasures and 10 errors: 31 + 20 = 51
    let mut bad = word;
    let eras: Vec<usize> = (0..31).collect();
    for &p in &eras {
        bad[p] ^= 9;
    }
    for p in 40..50 {
        bad[p] ^= 33;
    }
    let (fixed, n) = rs_decode(&bad, &eras).unwrap();
    assert_eq!(fixed, word);
    assert_eq!(n, 10);
    // one more error is too many
    bad[55] ^= 1;
    assert!(rs_decode(&bad, &eras).is_none());
}

#[test]
// Tests [@ANCHOR: jt65_unpack_message]
// Tests [@ANCHOR: ham_digital_modes:jt65_call_char]
// Tests [@ANCHOR: ham_digital_modes:jt65_unpack_call]
// Tests [@ANCHOR: ham_digital_modes:jt65_unpack_grid]
fn messages_unpack_to_what_was_packed() {
    for line in include_str!("../fixtures/jt65/tones.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let input = line.split('|').next().unwrap();
        let (sym, flag) = pack_message(input).unwrap();
        let expect = match input {
            "CQ 000 K1ABC FN42" => "CQ 0 K1ABC FN42",
            "THIS IS FREE TEXT" => "THIS IS FREE",
            other => other.strip_suffix(" OOO").unwrap_or(other),
        };
        assert_eq!(unpack_message(&sym).as_deref(), Some(expect), "{input}");
        assert_eq!(flag, input.ends_with(" OOO"));
    }
}

#[test]
// Tests [@ANCHOR: jt65_decode_audio]
// Tests [@ANCHOR: jt65_decoded]
// Tests [@ANCHOR: ham_digital_modes:jt65_interleave_inverse_for_decode]
// Tests [@ANCHOR: ham_digital_modes:jt65_tone_energy]
// Tests [@ANCHOR: ham_digital_modes:jt65_find_candidates]
fn a_clean_signal_decodes_at_any_offset_and_frequency() {
    let sig = signal("K1ABC W9XYZ EN34", 1270.0);
    for (off, f0) in [(0usize, 1270.0), (12_345, 1270.0)] {
        let audio = channel(&[(&sig, off)], sig.len() + off + 24_000, FS, 40.0, 3);
        let d = decode_audio(&audio, FS, 1.0, 1000.0, 1600.0, 3.0);
        assert_eq!(d.len(), 1, "offset {off}: {d:?}");
        assert_eq!(d[0].text, "K1ABC W9XYZ EN34");
        assert!((d[0].frequency_hz - f0).abs() < 0.5);
        assert!(
            (d[0].start_s - off as f64 / FS).abs() < 0.03,
            "{} vs {}",
            d[0].start_s,
            off as f64 / FS
        );
    }
    let sig = signal("CQ DX W1AW FN31", 1733.3);
    let audio = channel(&[(&sig, 5000)], sig.len() + 30_000, FS, 40.0, 4);
    let d = decode_audio(&audio, FS, 1.0, 1500.0, 2000.0, 3.0);
    assert_eq!(d[0].text, "CQ DX W1AW FN31");
    assert!((d[0].frequency_hz - 1733.3).abs() < 0.5);
}

#[test]
// Tests [@ANCHOR: jt65_decode_audio]
fn the_flag_and_free_text_come_through() {
    let sig = signal("K1ABC W9XYZ EN34 OOO", 1400.0);
    let audio = channel(&[(&sig, 9000)], sig.len() + 30_000, FS, 20.0, 5);
    assert_eq!(
        decode_audio(&audio, FS, 1.0, 1200.0, 1700.0, 3.0)[0].text,
        "K1ABC W9XYZ EN34 OOO"
    );
    let sig = signal("TNX FOR QSO 73", 1400.0);
    let audio = channel(&[(&sig, 9000)], sig.len() + 30_000, FS, 20.0, 6);
    assert_eq!(
        decode_audio(&audio, FS, 1.0, 1200.0, 1700.0, 3.0)[0].text,
        "TNX FOR QSO 73"
            .chars()
            .take(13)
            .collect::<String>()
            .trim_end()
    );
}

#[test]
// Tests [@ANCHOR: jt65_decode_audio]
fn decodes_in_noise_at_minus_20_and_minus_22_db() {
    let sig = signal("K1ABC W9XYZ -15", 1500.0);
    for (seed, snr) in [
        (1u64, -20.0),
        (2, -20.0),
        (3, -22.0),
        (104, -22.0),
        (105, -22.0),
    ] {
        let audio = channel(&[(&sig, 7000)], sig.len() + 30_000, FS, snr, seed);
        let d = decode_audio(&audio, FS, 1.0, 1300.0, 1700.0, 3.0);
        assert_eq!(
            d.first().map(|x| x.text.as_str()),
            Some("K1ABC W9XYZ -15"),
            "seed {seed}"
        );
    }
}

#[test]
// Tests [@ANCHOR: jt65_decode_audio]
fn two_signals_100_hz_apart_both_decode_and_noise_alone_decodes_nothing() {
    let a = signal("K1ABC W9XYZ EN34", 1300.0);
    let b = signal("CQ N6BP DM04", 1450.0);
    let audio = channel(&[(&a, 6000), (&b, 15_000)], a.len() + 40_000, FS, 5.0, 8);
    let d = decode_audio(&audio, FS, 1.0, 1100.0, 1700.0, 3.0);
    let texts: Vec<&str> = d.iter().map(|x| x.text.as_str()).collect();
    assert!(
        texts.contains(&"K1ABC W9XYZ EN34") && texts.contains(&"CQ N6BP DM04"),
        "{texts:?}"
    );
    let noise = channel(&[], 60 * 12000, FS, -50.0, 9);
    assert!(decode_audio(&noise, FS, 1.0, 300.0, 2800.0, 3.0).is_empty());
}

#[test]
fn baud_is_11025_over_4096() {
    assert!((BAUD - 2.691_650_390_625).abs() < 1e-12);
}
