// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4/FST4W CRC-24 and LDPC(240,101)/(240,74) tests against golden values produced by WSJT-X (the oracle, see tools/fst4_oracle),
//! plus belief-propagation decoding.
use super::fst4_golden::golden;
use ham_digital_modes::fst4::ldpc;
use ham_digital_modes::ftx::ft4::scramble;

fn msg77(e: &super::fst4_golden::Golden) -> [u8; 77] {
    let mut s = [0u8; 77];
    s.copy_from_slice(&e.info[..77]);
    scramble(&s) // the scrambling is its own inverse
}

fn msg50(e: &super::fst4_golden::Golden) -> [u8; 50] {
    let mut m = [0u8; 50];
    m.copy_from_slice(&e.info[..50]);
    m
}

#[test]
// Tests [@ANCHOR: fst4_crc24]
// Tests [@ANCHOR: fst4_info101]
// Tests [@ANCHOR: fst4_info74]
fn crc_and_information_bits_match_wsjtx() {
    let g = golden();
    assert!(g.iter().filter(|e| e.wspr).count() >= 5 && g.iter().filter(|e| !e.wspr).count() >= 15);
    for e in &g {
        if e.wspr {
            assert_eq!(ldpc::info74(&msg50(e)).to_vec(), e.info, "{}", e.msg);
            assert_eq!(
                ldpc::crc24(&e.info[..50]),
                crc_value(&e.info[50..]),
                "{}",
                e.msg
            );
        } else {
            assert_eq!(ldpc::info101(&msg77(e)).to_vec(), e.info, "{}", e.msg);
            assert_eq!(
                ldpc::crc24(&e.info[..77]),
                crc_value(&e.info[77..]),
                "{}",
                e.msg
            );
        }
    }
}

fn crc_value(bits: &[u8]) -> u32 {
    bits.iter().fold(0, |a, &b| (a << 1) | b as u32)
}

#[test]
// Tests [@ANCHOR: fst4_crc_ok]
fn crc_detects_a_flipped_bit() {
    for e in &golden() {
        assert!(ldpc::crc_ok(&e.info), "{}", e.msg);
        for i in [0, 10, e.info.len() - 1] {
            let mut bad = e.info.clone();
            bad[i] ^= 1;
            assert!(!ldpc::crc_ok(&bad), "{} bit {i}", e.msg);
        }
    }
}

#[test]
// Tests [@ANCHOR: fst4_code_tables]
// Tests [@ANCHOR: fst4_encode_info]
// Tests [@ANCHOR: fst4_encode101]
// Tests [@ANCHOR: fst4_encode74]
fn code_words_match_wsjtx() {
    for e in &golden() {
        let cw = if e.wspr {
            ldpc::encode74(&msg50(e))
        } else {
            ldpc::encode101(&msg77(e))
        };
        assert_eq!(cw.to_vec(), e.cw, "{}", e.msg);
    }
}

fn noise(state: &mut u64) -> f32 {
    // Sum of uniforms: close enough to Gaussian for a decoder test; unit variance.
    let mut s = 0.0f32;
    for _ in 0..12 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        s += (*state >> 40) as f32 / (1u64 << 24) as f32;
    }
    s - 6.0
}

fn llrs(cw: &[u8], sigma: f32, rng: &mut u64) -> [f32; 240] {
    let mut llr = [0f32; 240];
    for i in 0..240 {
        let x = if cw[i] == 1 { 1.0 } else { -1.0 };
        llr[i] = 2.0 * (x + sigma * noise(rng)) / (sigma * sigma);
    }
    llr
}

#[test]
// Tests [@ANCHOR: fst4_bp_info]
// Tests [@ANCHOR: fst4_bp_decode101]
// Tests [@ANCHOR: fst4_bp_decode74]
fn bp_decodes_noisy_code_words_and_rejects_noise() {
    let mut rng = 4242u64;
    let (mut ok, mut total) = (0, 0);
    for e in &golden() {
        // BPSK at sigma 0.7 (about 3 dB Eb/N0 at rate 0.42 / 0.31) is well inside what these codes correct.
        let llr = llrs(&e.cw, 0.7, &mut rng);
        total += 1;
        if e.wspr {
            if let Some((m, hard)) = ldpc::bp_decode74(&llr, 40) {
                assert_eq!(m, msg50(e), "{}", e.msg);
                assert!(hard > 0, "noise should have flipped some bits");
                ok += 1;
            }
        } else if let Some((m, _)) = ldpc::bp_decode101(&llr, 40) {
            assert_eq!(m, msg77(e), "{}", e.msg);
            ok += 1;
        }
    }
    assert!(ok >= total - 1, "{ok} of {total}");
    // Noise alone decodes to nothing (the CRC would have to match by chance).
    for _ in 0..100 {
        let mut llr = [0f32; 240];
        for l in llr.iter_mut() {
            *l = 2.0 * noise(&mut rng) / 0.5;
        }
        assert!(ldpc::bp_decode101(&llr, 30).is_none());
        assert!(ldpc::bp_decode74(&llr, 30).is_none());
    }
}

#[test]
// Tests [@ANCHOR: fst4_osd_info]
// Tests [@ANCHOR: fst4_osd_decode101]
// Tests [@ANCHOR: fst4_osd_decode74]
fn ordered_statistics_decoding_corrects_what_bp_cannot_and_refuses_noise() {
    let mut rng = 99u64;
    let (mut ok, mut total, mut bp_failed) = (0, 0, 0);
    for e in &golden() {
        // Heavy noise: about one bit in seven is wrong, past what belief propagation reliably corrects.
        let llr = llrs(&e.cw, 0.9, &mut rng);
        total += 1;
        let bp = if e.wspr {
            ldpc::bp_decode74(&llr, 40).is_some()
        } else {
            ldpc::bp_decode101(&llr, 40).is_some()
        };
        bp_failed += !bp as usize;
        let got = if e.wspr {
            ldpc::osd_decode74(&llr, 2, 48).map(|(m, errors)| (m.to_vec() == msg50(e), errors))
        } else {
            ldpc::osd_decode101(&llr, 2, 48).map(|(m, errors)| (m == msg77(e), errors))
        };
        if let Some((right, errors)) = got {
            assert!(right, "{}: wrong message", e.msg);
            assert!(errors > 10 && errors <= 48, "{}: {errors}", e.msg);
            ok += 1;
        }
    }
    assert!(ok >= total - 4, "{ok} of {total}");
    assert!(
        bp_failed >= 1 || ok == total,
        "belief propagation alone had nothing to fail on"
    );
    // Order 0 is enough for a clean word; the error limit is enforced.
    let e = &golden()[0];
    let clean: Vec<f32> =
        e.cw.iter()
            .map(|&b| if b == 1 { 4.0 } else { -4.0 })
            .collect();
    let clean: [f32; 240] = clean.try_into().unwrap();
    assert_eq!(ldpc::osd_decode101(&clean, 0, 0), Some((msg77(e), 0)));
    let mut off = clean;
    // Five bits wrong but doubtful (small LLRs), so they fall outside the most reliable set.
    for l in off.iter_mut().take(5) {
        *l = -*l * 0.1;
    }
    assert!(
        ldpc::osd_decode101(&off, 2, 3).is_none(),
        "five errors exceed a limit of three"
    );
    assert_eq!(
        ldpc::osd_decode101(&off, 2, 5).map(|(m, _)| m),
        Some(msg77(e))
    );
    // Noise alone decodes to nothing at the receiver's limit of 48.
    for _ in 0..100 {
        let mut llr = [0f32; 240];
        for l in llr.iter_mut() {
            *l = 2.0 * noise(&mut rng) / 0.5;
        }
        assert!(ldpc::osd_decode101(&llr, 2, 48).is_none());
        assert!(ldpc::osd_decode74(&llr, 2, 48).is_none());
    }
}
