// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the Mercury PSK3 and PSKC frames: sizes, layout, burst and receiver. Pure computation, no I/O.
//! Agreement with the real Mercury 1.9.27 is checked by `tools/mercury_oracle/diff.py --psk`.

use super::*;

/// White-ish noise from a fixed generator, plus the audio, scaled so the signal's rms over its noise rms is `snr_db`
/// (in the full 4 kHz band; the receiver's carrier filters see about a fifth of it).
fn noisy(audio: &[i16], snr_db: f64, seed: u32) -> Vec<i16> {
    let rms = (audio.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / audio.len() as f64).sqrt();
    let nr = rms / 10f64.powf(snr_db / 20.0);
    let mut s = seed;
    audio
        .iter()
        .map(|v| {
            // sum of 12 uniforms: close to a unit Gaussian
            let mut g = -6.0;
            for _ in 0..12 {
                g += xs32(&mut s) as f64 / 4_294_967_296.0;
            }
            (*v as f64 + g * nr).round().clamp(-32768.0, 32767.0) as i16
        })
        .collect()
}

fn padded(audio: &[i16], lead: usize, tail: usize) -> Vec<i16> {
    let mut v = vec![0i16; lead];
    v.extend_from_slice(audio);
    v.extend(std::iter::repeat_n(0i16, tail));
    v
}

fn payload(m: &Psk) -> Vec<u8> {
    (0..m.payload_bytes()).map(|i| (i * 7 + 3) as u8).collect()
}

// Tests [@ANCHOR: mercury_psk_modem]
// Tests [@ANCHOR: mercury_psk_layout]
// Tests [@ANCHOR: mercury_psk_new]
// Tests [@ANCHOR: mercury_psk_codeword]
// Tests [@ANCHOR: mercury_psk_pulse]
// Tests [@ANCHOR: mercury_psk_tx_samples]
// Tests [@ANCHOR: mercury_psk_level]
// Tests [@ANCHOR: mercury_psk_level_by_name]
#[test]
fn sizes_and_layout() {
    let (a, c) = (Psk::new(&PSK3), Psk::new(&PSKC));
    assert_eq!(
        (a.frame_bytes(), a.payload_bytes(), a.tx_samples()),
        (135, 133, 30881)
    );
    assert_eq!(
        (c.frame_bytes(), c.payload_bytes(), c.tx_samples()),
        (16, 14, 11521)
    );
    assert_eq!(data_cells(&PSK3), 1086);
    assert_eq!(data_cells(&PSKC), 324);
}

// Tests [@ANCHOR: mercury_psk_modulate]
#[test]
fn burst_has_the_peak_and_length() {
    for lv in [&PSK3, &PSKC] {
        let m = Psk::new(lv);
        let a = m.modulate(&m.make_frame(&payload(&m), 0));
        assert_eq!(a.len(), m.tx_samples());
        assert_eq!(a.iter().map(|v| v.unsigned_abs()).max().unwrap(), 16384);
        // nothing outside the carriers' band: the energy above 3 kHz is tiny
        let hi: f64 = (0..a.len() - 1)
            .map(|i| (a[i + 1] as f64 - a[i] as f64).powi(2))
            .sum::<f64>();
        let all: f64 = a.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
        assert!(hi < 4.0 * all, "{hi} {all}");
    }
}

// Tests [@ANCHOR: mercury_psk_demod]
#[test]
fn clean_round_trip_both_frames() {
    for lv in [&PSK3, &PSKC] {
        let m = Psk::new(lv);
        let f = m.make_frame(&payload(&m), 0);
        let a = padded(&m.modulate(&f), 2000, 4000);
        let d = m.demod(&a, 0, true).expect("clean frame decodes");
        assert_eq!(d.frame, f);
        assert!(!d.seeded);
        assert!(d.raw_snr_db > 14.0, "{}", d.raw_snr_db);
    }
}

// Tests [@ANCHOR: mercury_psk_rx]
// Tests [@ANCHOR: mercury_psk_rx_new]
// Tests [@ANCHOR: mercury_psk_rx_step]
// Tests [@ANCHOR: mercury_psk_rx_feed]
// Tests [@ANCHOR: mercury_psk_rx_reset]
// Tests [@ANCHOR: mercury_psk_unit]
// Tests [@ANCHOR: mercury_psk_clip]
#[test]
fn seeded_frame_needs_its_seed() {
    let m = Psk::new(&PSKC);
    let f = m.make_frame(&payload(&m), 0x1234);
    let a = padded(&m.modulate(&f), 1000, 3000);
    let d = m.demod(&a, 0x1234, false).unwrap();
    assert!(d.seeded);
    assert_eq!(d.frame, f);
    assert!(m.demod(&a, 0x4321, false).is_none());
    assert!(m.demod(&a, 0, true).is_none());
    // a plain frame is taken by a seeded receiver only when it accepts plain
    let p = padded(&m.modulate(&m.make_frame(&payload(&m), 0)), 1000, 3000);
    assert!(m.demod(&p, 0x1234, false).is_none());
    assert!(!m.demod(&p, 0x1234, true).unwrap().seeded);
}

/// The audio moved up by `df` Hz (analytic signal by FFT, rotated, real part).
fn shift(audio: &[i16], df: f64) -> Vec<i16> {
    use rustfft::FftPlanner;
    let n = audio.len();
    let mut p = FftPlanner::<f64>::new();
    let (f, b) = (p.plan_fft_forward(n), p.plan_fft_inverse(n));
    let mut x: Vec<C64> = audio.iter().map(|v| C64::new(*v as f64, 0.0)).collect();
    f.process(&mut x);
    for (i, v) in x.iter_mut().enumerate() {
        if i == 0 || (n.is_multiple_of(2) && i == n / 2) {
            continue;
        }
        if i < n.div_ceil(2) {
            *v *= 2.0;
        } else {
            *v = C64::new(0.0, 0.0);
        }
    }
    b.process(&mut x);
    x.iter()
        .enumerate()
        .map(|(i, v)| {
            let r = v / n as f64 * C64::from_polar(1.0, 2.0 * PI * df * i as f64 / FS);
            r.re.round().clamp(-32768.0, 32767.0) as i16
        })
        .collect()
}

// Tests [@ANCHOR: mercury_psk_decode_at]
#[test]
fn decodes_through_noise_and_a_dial_offset() {
    for (lv, snr, df) in [
        (&PSK3, -3.0, 0.0),
        (&PSKC, -3.0, 0.0),
        (&PSK3, 12.0, 12.0),
        (&PSKC, 12.0, -15.0),
    ] {
        let m = Psk::new(lv);
        let f = m.make_frame(&payload(&m), 0);
        let clean = padded(&m.modulate(&f), 3000, 5000);
        let a = noisy(&shift(&clean, df), snr, 77);
        let d = m
            .demod(&a, 0, true)
            .unwrap_or_else(|| panic!("{} at {snr} dB, {df} Hz", lv.name));
        assert_eq!(d.frame, f);
    }
}

// Tests [@ANCHOR: mercury_psk_burst_snr]
#[test]
fn snr_scale_follows_the_knots() {
    assert!((burst_snr(5.9) - -6.4).abs() < 1e-5);
    assert!((burst_snr(9.5) - -1.4).abs() < 1e-5);
    assert!((burst_snr(16.6) - 6.6).abs() < 1e-5);
    assert!((burst_snr(20.0) - 10.0).abs() < 1e-4);
    assert!((burst_snr(3.0) - -9.3).abs() < 1e-4);
    assert!((burst_snr(6.25) - -5.9).abs() < 1e-4);
}

// Tests [@ANCHOR: mercury_psk_xorshift32]
#[test]
fn xorshift_matches_the_reference_sequence() {
    let mut s = 1u32;
    assert_eq!(xs32(&mut s), 270369);
    assert_eq!(xs32(&mut s), 67634689);
}

/// 32 samples (every n/32-th, from sample 7) of the frame for `payload()`, taken when `diff.py --psk` showed the frame equal to
/// Mercury 1.9.27's own to within one least significant bit.
const FINGERPRINT_PSK3: [i16; 32] = [
    -1770, 10430, 9144, 15334, 5002, 13306, -2236, 6108, -14940, 11322, 8984, -5136, 15647, 7418,
    13777, 15076, 15122, -10733, 4728, 6645, -10110, -11676, -13149, -12261, -14447, 6677, 6310,
    -14914, -1847, -12613, -14799, -10667,
];
const FINGERPRINT_PSKC: [i16; 32] = [
    1788, 3987, -5374, 2036, -6374, -16013, 7310, 796, -7722, 11109, 3579, 5114, 14157, -787,
    -14565, -1459, 12256, -14701, 7789, 14429, -14936, -14664, -14395, -2640, 11247, -7113, 14583,
    15631, 5281, -6831, 15122, 10405,
];

// Tests [@ANCHOR: mercury_psk_make_frame]
#[test]
fn frame_matches_the_recorded_samples() {
    for (lv, want) in [(&PSK3, FINGERPRINT_PSK3), (&PSKC, FINGERPRINT_PSKC)] {
        let m = Psk::new(lv);
        let a = m.modulate(&m.make_frame(&payload(&m), 0));
        let got: Vec<i16> = (0..32).map(|i| a[i * a.len() / 32 + 7]).collect();
        assert_eq!(got, want, "{}", lv.name);
    }
}
