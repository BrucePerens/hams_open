// SPDX-License-Identifier: LGPL-3.0-or-later

//! Tests of the Mercury MFSK floor mode: frame check, code, interleaver, burst and its demodulator. Pure computation, no I/O.
//! Agreement with the real Mercury binary is checked by `tools/mercury_oracle/diff.py`.

use super::*;

// Tests [@ANCHOR: mercury_mfsk_crc16]
#[test]
fn crc16_is_ccitt_false() {
    assert_eq!(crc16(b"123456789"), 0x29B1);
    assert_eq!(crc16(&[]), 0xFFFF);
}

// Tests [@ANCHOR: mercury_mfsk_make_frame]
// Tests [@ANCHOR: mercury_mfsk_frame_ok]
#[test]
fn frame_check_and_seed() {
    let f = make_frame(b"hello", 0);
    assert!(frame_ok(&f, 0));
    assert!(!frame_ok(&f, 0x1234));
    let g = make_frame(b"hello", 0x1234);
    assert!(frame_ok(&g, 0x1234) && !frame_ok(&g, 0));
    let mut bad = f;
    bad[3] ^= 1;
    assert!(!frame_ok(&bad, 0));
    // A payload over 98 bytes is cut to 98.
    assert_eq!(make_frame(&[7u8; 120], 0)[..98], [7u8; 98]);
}

// Tests [@ANCHOR: mercury_mfsk_interleaver]
#[test]
fn interleaver_is_a_fixed_permutation() {
    let p = interleaver(N);
    let mut seen = vec![false; N];
    for &i in &p {
        assert!(!seen[i]);
        seen[i] = true;
    }
    assert_eq!(p, interleaver(N));
    assert_ne!(p[..16], (0..16).collect::<Vec<_>>()[..]);
}

fn rand_bits(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s & 1) as u8
        })
        .collect()
}

// Tests [@ANCHOR: mercury_mfsk_ldpc_struct]
// Tests [@ANCHOR: mercury_mfsk_ldpc_encode]
#[test]
fn encoded_words_satisfy_every_check() {
    let ldpc = Ldpc::new();
    assert_eq!(ldpc.checks.len(), K);
    for seed in 1..4 {
        let c = ldpc.encode(&rand_bits(K, seed));
        for row in &ldpc.checks {
            assert_eq!(row.iter().fold(0u8, |p, &v| p ^ c[v]), 0);
        }
    }
}

// Tests [@ANCHOR: mercury_mfsk_ldpc_decode]
#[test]
fn decode_corrects_flipped_bits_and_fails_on_garbage() {
    let ldpc = Ldpc::new();
    let info = rand_bits(K, 9);
    let c = ldpc.encode(&info);
    let mut llr: Vec<f32> = c.iter().map(|&b| if b == 0 { 4.0 } else { -4.0 }).collect();
    for i in (0..N).step_by(25) {
        llr[i] = -llr[i]; // 64 hard errors
    }
    assert_eq!(ldpc.decode(&llr, 50), Some(info));
    let garbage: Vec<f32> = rand_bits(N, 5)
        .iter()
        .map(|&b| if b == 0 { 5.0 } else { -5.0 })
        .collect();
    assert_eq!(ldpc.decode(&garbage, 50), None);
}

/// White noise from a fixed generator (Box-Muller over xorshift).
fn noise(n: usize, sigma: f64, seed: u64) -> Vec<f64> {
    let mut s = seed;
    let mut u = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        ((s >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    (0..n)
        .map(|_| sigma * (-2.0 * u().ln()).sqrt() * (2.0 * PI * u()).cos())
        .collect()
}

fn with_noise(x: &[i16], lead: usize, snr_db: f64, seed: u64) -> Vec<i16> {
    let p = x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / x.len() as f64;
    let sigma = (p / 10f64.powf(snr_db / 10.0) * 4000.0 / 3000.0).sqrt();
    let n = noise(x.len() + lead + 8000, sigma, seed);
    let mut y: Vec<f64> = n;
    for (i, &v) in x.iter().enumerate() {
        y[lead + i] += v as f64;
    }
    let peak = y.iter().fold(0.0f64, |a, &v| a.max(v.abs()));
    let k = (28000.0 / peak).min(1.0);
    y.iter().map(|&v| (v * k).round() as i16).collect()
}

// Tests [@ANCHOR: mercury_mfsk_modulate]
#[test]
fn burst_has_the_specified_length_and_level() {
    let b = modulate(&make_frame(b"x", 0));
    assert_eq!(b.len(), BURST_SAMPLES);
    assert_eq!(BURST_SAMPLES, 104_960);
    let peak = b.iter().map(|&v| (v as i32).abs()).max().unwrap();
    assert!((12_000..20_000).contains(&peak), "peak {peak}");
    // The preamble's first tone is tone 4: 1984.375 - 4 * 31.25 = 1859.375 Hz.
    let (re, im) = corr(
        &FLOOR,
        &b.iter().map(|&v| v as f64).collect::<Vec<_>>(),
        GUARD + 32,
        4,
        0,
    );
    assert!(re * re + im * im > 1e9);
}

// Tests [@ANCHOR: mercury_mfsk_decoded_struct]
// Tests [@ANCHOR: mercury_mfsk_demodulate]
#[test]
fn burst_round_trips_clean_late_and_noisy() {
    let f = make_frame(b"Hello, Mercury", 0);
    let b = modulate(&f);
    let clean = with_noise(&b, 4000, 60.0, 1);
    let d = demodulate(&clean, 0, true).expect("clean");
    assert_eq!(d.frame, f);
    assert!(d.start.abs_diff(4000) < 40);
    for (snr, seed) in [(-8.0, 2), (-11.0, 3)] {
        let n = with_noise(&b, 5000, snr, seed);
        assert_eq!(
            demodulate(&n, 0, true).expect("noisy").frame,
            f,
            "snr {snr}"
        );
    }
    // Only noise: nothing.
    assert!(demodulate(
        &with_noise(&vec![0; BURST_SAMPLES], 100, 0.0, 4)[..BURST_SAMPLES + 4000],
        0,
        true
    )
    .is_none());
}

// Tests [@ANCHOR: mercury_mfsk_demodulate]
#[test]
fn seed_is_enforced_unless_plain_is_accepted() {
    let b = modulate(&make_frame(b"seeded", 0xBEEF));
    let x = with_noise(&b, 3000, 60.0, 1);
    assert!(demodulate(&x, 0xBEEF, false).is_some());
    assert!(demodulate(&x, 0, false).is_none());
    let p = with_noise(&modulate(&make_frame(b"plain", 0)), 3000, 60.0, 1);
    assert!(demodulate(&p, 0xBEEF, false).is_none());
    assert!(demodulate(&p, 0xBEEF, true).is_some());
}

// Tests [@ANCHOR: mercury_mfsk_pattern]
#[test]
fn patterns_are_sixteen_hopped_symbols() {
    assert_eq!(pattern(&ACK_TONES).len(), 16 * SYM);
    assert_eq!(pattern_tone(&ACK_TONES, 0), 8);
    assert_eq!(pattern_tone(&ACK_TONES, 1), 14 + 13);
    assert_eq!(pattern_tone(&BREAK_TONES, 9), (BREAK_TONES[1] + 117) % 32);
    // The second symbol carries tone 27: strongest probe is 27.
    let x: Vec<f64> = pattern(&ACK_TONES).iter().map(|&v| v as f64).collect();
    let best = (0..TONES).max_by(|&a, &b| {
        let e = |t| {
            let (r, i) = corr(&FLOOR, &x, SYM + GUARD + 16, t, 0);
            r * r + i * i
        };
        e(a).partial_cmp(&e(b)).unwrap()
    });
    assert_eq!(best, Some(27));
}

// The internals are exercised through the round trips above and by the oracle harness.
// Tests [@ANCHOR: mercury_mfsk_synth_struct]
// Tests [@ANCHOR: mercury_mfsk_synth_new]
// Tests [@ANCHOR: mercury_mfsk_synth_symbol]
// Tests [@ANCHOR: mercury_mfsk_bandpass]
// Tests [@ANCHOR: mercury_mfsk_corr]
// Tests [@ANCHOR: mercury_mfsk_data_llrs]
// Tests [@ANCHOR: mercury_mfsk_data_peakiness]
// Tests [@ANCHOR: mercury_mfsk_data_tones]
// Tests [@ANCHOR: mercury_mfsk_find_syncs]
// Tests [@ANCHOR: mercury_mfsk_gray_to_binary]
// Tests [@ANCHOR: mercury_mfsk_probe_table]
// Tests [@ANCHOR: mercury_mfsk_probe_table_type]
// Tests [@ANCHOR: mercury_mfsk_refine]
// Tests [@ANCHOR: mercury_mfsk_sync_metric]
// Tests [@ANCHOR: mercury_mfsk_tool_main]
// Tests [@ANCHOR: mercury_mfsk_tool_write_s32]
// Tests [@ANCHOR: mercury_mfsk_ldpc_new]

// Tests [@ANCHOR: mercury_mfsk_demodulate]
#[test]
fn a_burst_flush_with_the_buffers_start_or_end_is_decoded() {
    let f = make_frame(b"edge", 0);
    let b = modulate(&f);
    for (lead, tail) in [(0, 0), (0, 16), (16, 0), (8, 8), (24, 0)] {
        let mut x = vec![0i16; lead];
        x.extend(&b);
        x.resize(x.len() + tail, 0);
        let d = demodulate(&x, 0, true).unwrap_or_else(|| panic!("lead {lead} tail {tail}"));
        assert_eq!(d.frame, f);
        assert!(
            d.start + 32 >= lead && d.start <= lead,
            "lead {lead} start {}",
            d.start
        );
    }
}

// Tests [@ANCHOR: mercury_mfsk_snr3k]
// Tests [@ANCHOR: mercury_mfsk_bandpass_taps]
#[test]
fn a_decoded_burst_reports_its_snr_within_a_db() {
    let f = make_frame(b"snr", 0);
    for g in [&FLOOR, &W2, &N500] {
        let b = modulate_in(g, &f);
        let cases: &[(f64, f64)] = if g == &W2 {
            &[
                (-8.0, 0.0),
                (0.0, 0.0),
                (10.0, 23.0),
                (20.0, -41.0),
                (30.0, 0.0),
            ]
        } else {
            &[
                (-10.0, 0.0),
                (0.0, 0.0),
                (10.0, 23.0),
                (20.0, -41.0),
                (30.0, 0.0),
            ]
        };
        for &(snr, hz) in cases {
            for seed in 1..=2 {
                let x = with_noise(&b, 3000, snr, seed);
                let x = if hz == 0.0 { x } else { shift(&x, hz) };
                let d = demodulate_in(g, &x, 0, true)
                    .unwrap_or_else(|| panic!("{} {snr} dB {hz} Hz", g.name));
                assert!(
                    (f64::from(d.snr_db) - snr).abs() < 1.0,
                    "{} {snr} dB {hz} Hz read {}",
                    g.name,
                    d.snr_db
                );
            }
        }
    }
}

// Tests [@ANCHOR: mercury_mfsk_geom]
// Tests [@ANCHOR: mercury_mfsk_geom_guard]
// Tests [@ANCHOR: mercury_mfsk_geom_sym]
// Tests [@ANCHOR: mercury_mfsk_geom_burst_samples]
// Tests [@ANCHOR: mercury_mfsk_modulate_in]
// Tests [@ANCHOR: mercury_mfsk_tone_hz]
#[test]
fn mfsk2k_burst_has_its_geometry_and_tones() {
    assert_eq!(
        (W2.guard(), W2.sym(), W2.burst_samples()),
        (32, 160, 52_480)
    );
    assert_eq!((FLOOR.sym(), FLOOR.burst_samples()), (SYM, BURST_SAMPLES));
    assert_eq!(W2.fc, 1468.75);
    assert_eq!((tone_hz(&W2, 0, 0), tone_hz(&W2, 31, 0)), (2468.75, 531.25));
    assert_eq!(
        (tone_hz(&FLOOR, 0, 0), tone_hz(&FLOOR, 31, 1)),
        (1984.375, 1015.625 + 15.625)
    );
    assert_eq!(tone_hz(&W2, 0, -6), 2468.75 - 93.75);
    let b = modulate_in(&W2, &make_frame(b"two kHz", 0));
    assert_eq!(b.len(), 52_480);
    // the floor's level: a peak of about 2200 sqrt 50, and the floor's waveform is unchanged by the geometry
    let peak = b.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!((14_000..=16_000).contains(&peak), "{peak}");
    assert_eq!(
        modulate(&make_frame(b"x", 0)),
        modulate_in(&FLOOR, &make_frame(b"x", 0))
    );
    // the first preamble symbol is tone 4 on 2218.75 Hz: its body (after the guard) correlates fully with it
    let x: Vec<f64> = b[32..160].iter().map(|&v| f64::from(v)).collect();
    let (mut re, mut im, mut e) = (0.0, 0.0, 0.0);
    for (n, &v) in x.iter().enumerate() {
        let w = 2.0 * PI * 2218.75 * (n + 32) as f64 / FS;
        re += v * w.cos();
        im += v * w.sin();
        e += v * v;
    }
    assert!((re * re + im * im) / (e * 64.0) > 0.95);
}

// Tests [@ANCHOR: mercury_mfsk_demodulate_in]
#[test]
fn mfsk2k_round_trips_clean_off_frequency_noisy_and_flush() {
    let f = make_frame(b"level one", 0);
    let b = modulate_in(&W2, &f);
    for (lead, snr, hz) in [
        (4000, 60.0, 0.0),
        (0, 60.0, 0.0),
        (1234, 0.0, 0.0),
        (3000, -3.0, 0.0),
        (2000, 20.0, 47.0),
        (2000, 20.0, -80.0),
    ] {
        let x = with_noise(&shift(&b, hz), lead, snr, 7);
        let d = demodulate_in(&W2, &x, 0, true)
            .unwrap_or_else(|| panic!("lead {lead} snr {snr} hz {hz}"));
        assert_eq!(d.frame, f);
        assert!(d.start.abs_diff(lead) <= 32, "{} {lead}", d.start);
    }
    // the two geometries do not read each other's bursts
    assert!(demodulate(&with_noise(&b, 3000, 60.0, 1), 0, true).is_none());
    assert!(demodulate_in(&W2, &with_noise(&modulate(&f), 3000, 60.0, 1), 0, true).is_none());
}

/// `x` moved up by `hz` (single sideband shift through the analytic signal).
fn shift(x: &[i16], hz: f64) -> Vec<i16> {
    if hz == 0.0 {
        return x.to_vec();
    }
    use rustfft::num_complex::Complex64 as C;
    let n = x.len();
    let mut p = rustfft::FftPlanner::<f64>::new();
    let mut a: Vec<C> = x.iter().map(|&v| C::new(f64::from(v), 0.0)).collect();
    p.plan_fft_forward(n).process(&mut a);
    for (k, v) in a.iter_mut().enumerate() {
        *v *= if k == 0 {
            1.0
        } else if k < n / 2 {
            2.0
        } else {
            0.0
        };
    }
    p.plan_fft_inverse(n).process(&mut a);
    a.iter()
        .enumerate()
        .map(|(i, v)| {
            (v / n as f64 * C::from_polar(1.0, 2.0 * PI * hz * i as f64 / FS))
                .re
                .round() as i16
        })
        .collect()
}

// Tests [@ANCHOR: mercury_mfsk_geom_index]
#[test]
fn mfsk500_burst_has_its_geometry_and_tones() {
    assert_eq!(
        (N500.guard(), N500.sym(), N500.burst_samples()),
        (128, 640, 209_920)
    );
    assert_eq!((FLOOR.index(), W2.index(), N500.index()), (0, 1, 2));
    assert_eq!(N500.fc, 1492.1875);
    assert_eq!(
        (tone_hz(&N500, 0, 0), tone_hz(&N500, 31, 0)),
        (1742.1875, 1257.8125)
    );
    assert_eq!(tone_hz(&N500, 0, -12), 1742.1875 - 93.75);
    let b = modulate_in(&N500, &make_frame(b"five hundred", 0));
    assert_eq!(b.len(), 209_920);
    let peak = b.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!((14_000..=16_000).contains(&peak), "{peak}");
    // the first preamble symbol is tone 4 on 1679.6875 Hz: its body (after the guard) correlates fully with it
    let x: Vec<f64> = b[128..640].iter().map(|&v| f64::from(v)).collect();
    let (mut re, mut im, mut e) = (0.0, 0.0, 0.0);
    for (n, &v) in x.iter().enumerate() {
        let w = 2.0 * PI * 1679.6875 * (n + 128) as f64 / FS;
        re += v * w.cos();
        im += v * w.sin();
        e += v * v;
    }
    assert!((re * re + im * im) / (e * 256.0) > 0.95);
}

#[test]
fn mfsk500_round_trips_clean_off_frequency_noisy_and_flush() {
    let f = make_frame(b"the 500 Hz floor", 0);
    let b = modulate_in(&N500, &f);
    for (lead, snr, hz) in [
        (4000, 60.0, 0.0),
        (0, 60.0, 0.0),
        (1234, 0.0, 0.0),
        (3000, -9.0, 0.0),
        (2000, 20.0, 47.0),
        (2000, 20.0, -80.0),
    ] {
        let x = with_noise(&shift(&b, hz), lead, snr, 7);
        let d = demodulate_in(&N500, &x, 0, true)
            .unwrap_or_else(|| panic!("lead {lead} snr {snr} hz {hz}"));
        assert_eq!(d.frame, f);
        assert!(d.start.abs_diff(lead) <= 128, "{} {lead}", d.start);
    }
    // the floor does not read MFSK500's bursts, nor MFSK500 the floor's
    assert!(demodulate(&with_noise(&b, 3000, 60.0, 1), 0, true).is_none());
    assert!(demodulate_in(&N500, &with_noise(&modulate(&f), 3000, 60.0, 1), 0, true).is_none());
}
