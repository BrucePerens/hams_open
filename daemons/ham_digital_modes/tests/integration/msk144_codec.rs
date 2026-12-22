// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 encoder tests against golden values produced by WSJT-X (the oracle, see
//! tools/msk144_oracle): 77-bit packing, CRC-13 and LDPC(128,90) codewords, and the 144 channel
//! tones; plus belief-propagation decoding and the audio the tones make.
use ham_digital_modes::ftx::pack77;
use ham_digital_modes::msk144::{self, ldpc};

struct Golden {
    msg: String,
    bits: [u8; 77],
    cw: Vec<u8>,
    tones: Vec<u8>,
}

fn golden() -> Vec<Golden> {
    include_str!("../msk144_data/oracle_golden.txt")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            let digits = |s: &str| s.bytes().map(|c| c - b'0').collect::<Vec<u8>>();
            let mut bits = [0u8; 77];
            bits.copy_from_slice(&digits(f[2]));
            Golden {
                msg: f[0].into(),
                bits,
                cw: digits(f[3]),
                tones: digits(f[4]),
            }
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: msk144_crc13]
// Tests [@ANCHOR: msk144_generator]
// Tests [@ANCHOR: msk144_encode128]
fn codewords_match_wsjtx() {
    let g = golden();
    assert!(g.len() >= 20);
    for e in &g {
        assert_eq!(pack77(&e.msg), Some(e.bits), "{}", e.msg);
        assert_eq!(ldpc::encode128(&e.bits).to_vec(), e.cw, "{}", e.msg);
    }
}

#[test]
// Tests [@ANCHOR: msk144_frame_bits]
// Tests [@ANCHOR: msk144_tones_from_bits]
// Tests [@ANCHOR: msk144_tones]
fn tones_match_wsjtx() {
    for e in &golden() {
        assert_eq!(
            msk144::tones(&e.msg).unwrap().to_vec(),
            e.tones,
            "{}",
            e.msg
        );
        assert_eq!(
            msk144::tones_from_bits(&e.bits).to_vec(),
            e.tones,
            "{}",
            e.msg
        );
    }
}

#[test]
// Tests [@ANCHOR: msk144_crc_ok]
fn crc_detects_a_flipped_bit() {
    let g = golden();
    let mut cw = ldpc::encode128(&g[0].bits);
    assert!(ldpc::crc_ok(&cw[..90]));
    for i in 0..90 {
        cw[i] ^= 1;
        assert!(!ldpc::crc_ok(&cw[..90]), "bit {i}");
        cw[i] ^= 1;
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

#[test]
// Tests [@ANCHOR: msk144_bp_decode]
fn bp_decodes_noisy_codewords() {
    let g = golden();
    let mut rng = 12345u64;
    let mut ok = 0;
    for e in &g {
        let cw = ldpc::encode128(&e.bits);
        // BPSK with sigma 0.5 (about 4.5 dB Eb/N0 at rate 0.7) is well inside what the code corrects.
        let mut llr = [0f32; 128];
        for i in 0..128 {
            let x = if cw[i] == 1 { 1.0 } else { -1.0 };
            llr[i] = 2.0 * (x + 0.5 * noise(&mut rng)) / 0.25;
        }
        if let Some((m, _)) = ldpc::bp_decode(&llr, 20) {
            assert_eq!(m, e.bits, "{}", e.msg);
            ok += 1;
        }
    }
    assert!(ok >= g.len() - 1, "{ok} of {}", g.len());
    // Pure noise decodes to nothing.
    let mut false_ok = 0;
    for _ in 0..200 {
        let mut llr = [0f32; 128];
        for l in llr.iter_mut() {
            *l = 2.0 * noise(&mut rng) / 0.36;
        }
        false_ok += ldpc::bp_decode(&llr, 20).is_some() as usize;
    }
    assert_eq!(false_ok, 0);
}

#[test]
// Tests [@ANCHOR: msk144_modulate]
fn audio_is_continuous_fsk_at_the_two_tones() {
    let t = msk144::tones("CQ K1ABC FN42").unwrap();
    let a = msk144::modulate(&t, 1500.0, 1.0, 2);
    assert_eq!(a.len(), 2 * msk144::FRAME_SAMPLES);
    assert!(a[..864]
        .iter()
        .zip(&a[864..])
        .all(|(x, y)| (x - y).abs() < 1e-5));
    // Correlate every tone slot against both candidate tones, over the slot's own 6 samples at its
    // true phase: the transmitted tone must match the signal exactly, so the slot's phase advance is
    // 6 * w * (centre +- 500). Check that through the phase differences of the analytic signal.
    let w = std::f64::consts::TAU / 12000.0;
    for (k, &tone) in t.iter().enumerate() {
        let want = w * (1500.0 + if tone == 1 { 500.0 } else { -500.0 });
        let s = &a[k * 6..k * 6 + 6];
        // cos(phi + want*n) obeys x[n+1] + x[n-1] = 2 cos(want) x[n].
        let mut num = 0.0f64;
        let mut den = 0.0f64;
        for n in 1..5 {
            num += (s[n + 1] + s[n - 1]) as f64 * s[n] as f64;
            den += 2.0 * (s[n] as f64) * (s[n] as f64);
        }
        let got = num / den;
        assert!(
            (got - want.cos()).abs() < 1e-3,
            "slot {k}: {got} vs {}",
            want.cos()
        );
    }
}
