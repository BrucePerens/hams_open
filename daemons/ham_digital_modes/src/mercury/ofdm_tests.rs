// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the Mercury OFDM data modes: sizes, code, interleaver, burst and receiver. Pure computation, no I/O.
//! Agreement with the real Mercury binary and modem library is checked by `tools/mercury_oracle/diff.py --ofdm`.

use super::*;

/// Per mode: payload bytes (CRC not counted), burst samples, and the burst's fingerprint for `test_payload`, taken when
/// diff.py showed the burst equal to Mercury's within one least significant bit. A mode is added by replacing its slot line.
const EXPECT: &[(&str, usize, usize, [i16; 32])] = &[
    (
        "DATAC1",
        510,
        35200,
        [
            0, -8708, -7046, -3920, -8753, 438, -2684, -7363, -5248, -2348, -4619, -14945, 5484,
            7019, 9913, -11118, -939, 2800, 598, 7090, -2321, -1895, 7719, 10768, 13511, 3198,
            -7516, 6964, 4920, 4050, -639, 1896,
        ],
    ),
    //
    (
        "DATAC3",
        126,
        27280,
        [
            1, -1344, -8354, 8765, 12924, -12899, -5509, -8527, 922, -6346, -4442, -4602, -10285,
            -3576, -2991, 2758, 3916, 10220, 6688, -3165, -1046, -3581, 1174, -12653, -5381,
            -12202, -497, 4095, 5251, 8884, -9147, -3704,
        ],
    ),
    //
    (
        "DATAC0",
        14,
        5280,
        [
            1, 1281, 2313, -9248, 688, 7243, -5986, 12636, -2092, 457, -2122, -11603, -4828, -2237,
            531, 1509, 8125, -13859, 103, 7642, 6249, 5695, 3121, -2106, 517, 6239, 247, 5975,
            -11463, -7882, -7280, -3935,
        ],
    ),
    //
    (
        "DATAC4",
        54,
        43120,
        [
            5, 7958, 15923, 5464, 204, -6559, -7997, -9772, -1365, 13046, 3784, -1065, -4959,
            -1749, 3363, 1653, -12809, 9928, 4494, 2945, 2434, -5376, 300, -13395, 5102, -9958,
            -4749, 5627, -3283, 7846, 6248, -2759,
        ],
    ),
    //
    (
        "DATAC13",
        14,
        17600,
        [
            -5, 10169, 905, -12330, -11447, -7401, -3534, -5298, -5929, 3611, -3875, -5214, -4263,
            1735, -4307, 7047, 12363, -3504, -16336, 659, 1460, 13623, -3046, -2079, 1628, 7598,
            3787, 1832, 8817, -9606, 14607, -12264,
        ],
    ),
    //
    (
        "DATAC14",
        3,
        5520,
        [
            -7, 3567, 10797, 497, -9897, -3418, 1382, 7898, -9211, -3765, -15066, 489, 3357,
            -15406, 14429, 3737, -66, 8101, -14210, -213, -12622, 3072, 4306, -11220, -14759,
            10704, 2874, 13702, -9969, 13516, -12716, -277,
        ],
    ),
    //
    (
        "DATAC15",
        30,
        31680,
        [
            -5, -5929, -807, -2089, 1539, -5408, -8964, 11210, 10262, 210, -2671, -5051, 10008,
            -5220, 4059, 6746, 3609, 12427, 8013, 11817, -6977, 8554, -4192, 5417, -5416, -9117,
            -3046, 7624, -2301, 1263, 14606, -12264,
        ],
    ),
    //
    (
        "DATAC16",
        14,
        26400,
        [
            -5, -5358, -8242, -3305, 1750, -1809, -12187, 1215, 4347, 6834, 1310, 638, 2804, 9102,
            3961, -1915, -3770, -2692, 6413, -3250, 4263, -1070, -4463, -4901, -15374, -3046,
            -5929, 7598, -5199, 8194, -15934, -12264,
        ],
    ),
    //
    (
        "DATAC17",
        1184,
        43520,
        [
            -2, -11790, -12645, 4795, -2382, -484, 15040, -3061, -5616, -7675, -3476, 10531, 3252,
            -5282, 9945, 79, -11985, 5144, 2631, 5008, -6607, 2926, 6840, 9849, -3013, -3830,
            -2590, 6418, 1539, -2810, -11048, -7352,
        ],
    ),
    //
    (
        "QAM16C2",
        1183,
        23040,
        [
            -2, -11723, 1623, 5094, 4227, -4764, 15177, 11568, -6274, -16235, 3649, -10340, 8708,
            8623, 5737, -13580, 3716, -6394, -7519, 121, -4395, 4594, 3949, 2898, 2038, -15235,
            -10855, 547, -5820, -7320, -7058, -10604,
        ],
    ),
    //
    (
        "DATAC17W",
        1170,
        35840,
        [
            0, 4656, -1953, -12751, -10575, -2616, -4707, 6639, -335, 1845, -8197, -2420, 4639,
            7780, 9135, 4767, 6383, 15491, 5434, 4772, -12768, -3589, -3617, -11949, 289, -9031,
            40, -2551, -943, 12252, 10746, 4633,
        ],
    ),
    //
    (
        "QAM16C2W",
        1169,
        19200,
        [
            0, 7533, 13034, 3078, -2021, 5559, -1232, -10890, 5766, 5181, -14707, 4927, -2310,
            -5813, 8609, 6468, -7224, -3243, 9370, 2064, -1827, 5616, 8888, 551, -1117, 9660,
            10111, 660, -7283, -10948, -4372, -4098,
        ],
    ),
    //
    (
        "DATAN1",
        243,
        33280,
        [
            -1, -8492, -3795, 1538, -5937, 7126, -1614, 2407, -9422, -4335, -8938, 8044, -3514,
            2930, -7659, -57, 6693, 3611, 7410, -4954, -12617, -4033, 827, 22, 977, 7204, 10567,
            -8504, -8486, -10331, -703, -11823,
        ],
    ),
    //
    (
        "QAM16N1",
        179,
        17920,
        [
            -1, -2707, 8971, -12820, -14254, 9627, -14344, 2555, -12840, -4352, 5046, -10641,
            13334, -8212, -1313, 69, 7709, 13241, 1219, -16022, -1122, -3836, -6698, 7999, -11884,
            3909, -16342, -3432, 9848, 12627, 10097, -4112,
        ],
    ),
    //
    (
        "QAM16N2",
        242,
        17920,
        [
            -1, -2707, 8971, -4442, -9413, 6685, -8009, 4205, -7540, -4395, -4000, 353, -13331,
            -6526, 5494, 16245, -16239, 9238, 1205, -2016, -6363, -2341, 13936, 5765, 15117, 1418,
            -11053, -6510, 1899, 12627, 10097, -4112,
        ],
    ),
];

fn expect(name: &str) -> &'static (&'static str, usize, usize, [i16; 32]) {
    EXPECT
        .iter()
        .find(|e| e.0 == name)
        .unwrap_or_else(|| panic!("no expectation for {name}"))
}

// Tests [@ANCHOR: mercury_ofdm_frame_bytes]
// Tests [@ANCHOR: mercury_ofdm_geometry]
// Tests [@ANCHOR: mercury_ofdm_mode]
// Tests [@ANCHOR: mercury_ofdm_geometry_sizes]
#[test]
fn frame_sizes_and_burst_lengths_follow_the_mode_table() {
    for m in MODES {
        let g = m.geometry(&Code::new(m.code));
        let e = expect(m.name);
        assert_eq!(m.frame_bytes(), e.1 + 2, "{}", m.name);
        assert_eq!((m.np + 2) * g.spf, e.2, "{}", m.name);
        assert_eq!(g.data_bits % 8, 0);
        // the unique word's positions are distinct and inside the packet
        let mut at = g.uw_sym_at.clone();
        at.dedup();
        assert_eq!(at.len(), g.uw_sym_at.len());
        assert!(*at.last().unwrap() < g.bits_per_packet / m.bps);
    }
}

// Tests [@ANCHOR: mercury_ofdm_next_prime]
// Tests [@ANCHOR: mercury_ofdm_interleave_map]
#[test]
fn interleaver_is_a_permutation_with_the_golden_prime_step() {
    for n in [3, 64, 128, 256, 1000, 8192] {
        let p = interleave_map(n);
        let mut seen = vec![false; n];
        for &i in &p {
            assert!(!seen[i]);
            seen[i] = true;
        }
    }
    // floor(256 / 1.62) = 158, the next prime is 163
    assert_eq!(interleave_map(256)[1], 163);
}

// Tests [@ANCHOR: mercury_ofdm_code_text]
// Tests [@ANCHOR: mercury_ofdm_code]
// Tests [@ANCHOR: mercury_ofdm_code_new]
// Tests [@ANCHOR: mercury_ofdm_code_parity]
// Tests [@ANCHOR: mercury_ofdm_code_decode]
#[test]
fn code_parity_checks_and_decoder_repairs_flipped_bits() {
    for name in ["H_256_512_4", "HRA_56_56"] {
        let c = Code::new(name);
        let info: Vec<u8> = (0..c.k).map(|i| ((i * 7 + i / 3) & 1) as u8).collect();
        let mut cw = info.clone();
        cw.extend(c.parity(&info));
        let mut llr: Vec<f32> = cw
            .iter()
            .map(|&b| if b == 0 { 4.0 } else { -4.0 })
            .collect();
        for i in [1usize, 17, 40] {
            llr[i] = -llr[i];
        }
        assert_eq!(c.decode(&llr, 100).unwrap(), info, "{name}");
    }
}

// Tests [@ANCHOR: mercury_ofdm_filter_taps]
// Tests [@ANCHOR: mercury_ofdm_twiddles]
// Tests [@ANCHOR: mercury_ofdm_point]
// Tests [@ANCHOR: mercury_ofdm_qpsk_point]
// Tests [@ANCHOR: mercury_ofdm_test_payload]
// Tests [@ANCHOR: mercury_ofdm_fingerprint]
// Tests [@ANCHOR: mercury_ofdm_make_frame]
// Tests [@ANCHOR: mercury_ofdm_ofdm]
// Tests [@ANCHOR: mercury_ofdm_chain]
// Tests [@ANCHOR: mercury_ofdm_known_frame]
// Tests [@ANCHOR: mercury_ofdm_known_symbols]
// Tests [@ANCHOR: mercury_ofdm_clip]
// Tests [@ANCHOR: mercury_ofdm_tx]
// Tests [@ANCHOR: mercury_ofdm_tx_new]
// Tests [@ANCHOR: mercury_ofdm_tx_packet_symbols]
// Tests [@ANCHOR: mercury_ofdm_tx_burst]
#[test]
fn burst_is_in_range_and_matches_the_waveform_mercury_produces() {
    for mode in MODES {
        let mut tx = Tx::new(mode);
        let b = tx.burst(&make_frame(mode, &test_payload(mode), 0));
        assert_eq!(b.len(), (mode.np + 2) * tx.g.spf);
        assert!(b.iter().all(|&v| (v as i32).abs() <= PEAK as i32));
        for (i, (&got, &want)) in fingerprint(&b)
            .iter()
            .zip(expect(mode.name).3.iter())
            .enumerate()
        {
            assert!(
                (got as i32 - want as i32).abs() <= 2,
                "{} sample {i}: {got} against {want}",
                mode.name
            );
        }
    }
}

/// `x` with its spectrum moved by `hz` (single sideband).
fn shifted(x: &[i16], hz: f64) -> Vec<i16> {
    let an = analytic(&x.iter().map(|&v| v as f64).collect::<Vec<_>>());
    an.iter()
        .enumerate()
        .map(|(i, v)| (v * C64::from_polar(1.0, 2.0 * PI * hz * i as f64 / FS)).re as i16)
        .collect()
}

// Tests [@ANCHOR: mercury_ofdm_mode_by_name]
// Tests [@ANCHOR: mercury_ofdm_row_dft]
// Tests [@ANCHOR: mercury_ofdm_decoded]
// Tests [@ANCHOR: mercury_ofdm_demodulate]
// Tests [@ANCHOR: mercury_ofdm_acquire]
// Tests [@ANCHOR: mercury_ofdm_read]
// Tests [@ANCHOR: mercury_ofdm_analytic]
#[test]
fn receiver_reads_each_modes_burst_with_silence_around_it() {
    for mode in MODES {
        let mut tx = Tx::new(mode);
        let frame = make_frame(mode, &test_payload(mode), 0);
        let mut x = vec![0i16; 3000];
        x.extend(tx.burst(&frame));
        x.extend(vec![0i16; 3000]);
        let rx = Tx::new(mode);
        let d = rx
            .demodulate(&x, 0, false)
            .unwrap_or_else(|| panic!("{} clean", mode.name));
        assert_eq!(d.frame, frame, "{}", mode.name);
        // the band-pass delays the burst by half its length (up to 120 samples)
        assert!(
            (3000..3300).contains(&d.start),
            "{} start {}",
            mode.name,
            d.start
        );
    }
}

// Tests [@ANCHOR: mercury_ofdm_demodulate]
#[test]
fn receiver_copes_with_dial_offset_noise_and_the_session_seed() {
    // The narrow modes only: the point is the receiver's search, which the harness runs on every mode against Mercury.
    for name in ["DATAC13"] {
        let mode = mode_by_name(name).unwrap();
        let mut tx = Tx::new(mode);
        let frame = make_frame(mode, &test_payload(mode), 0);
        let mut x = vec![0i16; 3000];
        x.extend(tx.burst(&frame));
        x.extend(vec![0i16; 3000]);
        let rx = Tx::new(mode);
        for hz in [30.0, -60.0] {
            assert_eq!(
                rx.demodulate(&shifted(&x, hz), 0, false).unwrap().frame,
                frame,
                "{name} at {hz} Hz"
            );
        }
        // light noise (deterministic)
        let mut s = 12345u64;
        let noisy: Vec<i16> = x
            .iter()
            .map(|&v| {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = ((s >> 40) as f64 / (1u64 << 24) as f64 - 0.5) * 2.0 * 1500.0;
                (v as f64 + u) as i16
            })
            .collect();
        assert_eq!(rx.demodulate(&noisy, 0, false).unwrap().frame, frame);
        // a wrong session seed is not accepted unless the plain CRC is allowed; silence is not a frame
        assert!(rx.demodulate(&x, 0x1234, false).is_none());
        assert!(rx.demodulate(&x, 0x1234, true).is_some());
        assert!(rx.demodulate(&vec![0i16; 20000], 0, true).is_none());
    }
}

// Tests [@ANCHOR: mercury_ofdm_qam_point]
// Tests [@ANCHOR: mercury_ofdm_point]
#[test]
fn constellations_have_unit_mean_power_and_distinct_points() {
    for bps in [2usize, 4] {
        let pts: Vec<C64> = (0..1usize << bps).map(|v| point(bps, v)).collect();
        let power: f64 = pts.iter().map(|p| p.norm_sqr()).sum::<f64>() / pts.len() as f64;
        assert!((power - 1.0).abs() < 1e-12, "{bps} bits: {power}");
        for i in 0..pts.len() {
            for j in 0..i {
                assert!((pts[i] - pts[j]).norm() > 0.3);
            }
        }
    }
    assert_eq!(point(2, 3), C64::new(-1.0, 0.0));
}

// Tests [@ANCHOR: mercury_ofdm_lcg_bits]
// Tests [@ANCHOR: mercury_ofdm_clip]
#[test]
fn known_bit_generator_and_clipper_follow_the_spec() {
    // s = (1103515245 s + 12345) mod 32768, a bit being s > 16384
    let mut s = 2u64;
    let want: Vec<u8> = (0..6)
        .map(|_| {
            s = (1103515245 * s + 12345) % 32768;
            (s > 16384) as u8
        })
        .collect();
    assert_eq!(lcg_bits(2, 6), want);
    let mut x = [C64::new(3.0 * PEAK, 0.0), C64::new(0.0, -PEAK / 2.0)];
    clip(&mut x);
    assert!((x[0].re - PEAK).abs() < 1e-9 && x[1].im == -PEAK / 2.0);
}

// Tests [@ANCHOR: mercury_ofdm_channel_at]
#[test]
fn channel_estimate_follows_a_line_through_the_pilots_and_averages_their_noise() {
    // pilots of a channel that drifts in phase and amplitude linearly: the estimate is exact between and beside them
    let h = |t: f64| C64::new(1.0 + 0.1 * t, 0.2 - 0.05 * t);
    let rows: Vec<Vec<C64>> = (0..6).map(|i| vec![h(i as f64)]).collect();
    for (p, u) in [(1usize, 0.0), (2, 0.5), (3, 0.9), (4, 0.25)] {
        let e = channel_at(&rows, 0, p, u);
        assert!((e - h(p as f64 + u)).norm() < 1e-9, "{p} {u}");
    }
    // a single noisy pilot moves the estimate by less than it moves the pilot (two pilots would pass it on at half weight
    // to the middle, four at under half)
    let mut noisy = rows.clone();
    noisy[2][0] += C64::new(0.4, 0.0);
    let moved = (channel_at(&noisy, 0, 2, 0.5) - h(2.5)).norm();
    assert!(moved < 0.2, "moved {moved}");
}

// Tests [@ANCHOR: mercury_ofdm_fingerprint]
#[test]
fn fingerprint_of_an_empty_or_one_sample_burst_is_defined() {
    assert_eq!(fingerprint(&[]), vec![0i16; 32]);
    assert_eq!(fingerprint(&[7]), vec![7i16; 32]);
}

/// `x` plus white Gaussian noise for an SNR in 3 kHz relative to the burst's power (Box-Muller over a fixed generator).
fn noisy(x: &[i16], lead: usize, snr_db: f64, seed: u64) -> Vec<i16> {
    let p = x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64;
    let sigma = (p / 10f64.powf(snr_db / 10.0) * 4000.0 / 3000.0).sqrt();
    let mut s = seed;
    let mut u = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        ((s >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut y: Vec<f64> = (0..x.len() + lead + 3000)
        .map(|_| sigma * (-2.0 * u().ln()).sqrt() * (2.0 * PI * u()).cos())
        .collect();
    for (i, &v) in x.iter().enumerate() {
        y[lead + i] += f64::from(v);
    }
    y.iter()
        .map(|&v| v.round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

// Tests [@ANCHOR: mercury_ofdm_snr3k]
// Tests [@ANCHOR: mercury_ofdm_pilot_rows]
// Tests [@ANCHOR: mercury_ofdm_equalised]
#[test]
fn a_decoded_packet_reports_its_snr_within_a_db() {
    for (name, snrs) in [
        ("DATAC13", [0.0, 10.0, 25.0]),
        ("DATAC1", [5.0, 15.0, 25.0]),
        ("QAM16C2", [10.0, 15.0, 25.0]),
    ] {
        let mode = mode_by_name(name).unwrap();
        let frame = make_frame(mode, &test_payload(mode), 0);
        let b = Tx::new(mode).burst(&frame);
        let rx = Tx::new(mode);
        for snr in snrs {
            for seed in 1..=2 {
                let d = rx
                    .demodulate(&noisy(&b, 3000, snr, seed), 0, true)
                    .unwrap_or_else(|| panic!("{name} at {snr} dB"));
                assert!(
                    (f64::from(d.snr_db) - snr).abs() < 1.0,
                    "{name} at {snr} dB read {}",
                    d.snr_db
                );
            }
        }
    }
}
