// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ordered-statistics decoding of the FT8/FT4 LDPC code, the fallback behind belief propagation.
use ham_digital_modes::ftx::{ldpc, pack77};

struct Rng(u64);
impl Rng {
    fn gauss(&mut self) -> f32 {
        let mut u = || {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 + 1.0) / (1u64 << 53) as f64
        };
        ((-2.0 * u().ln()).sqrt() * (2.0 * std::f64::consts::PI * u()).cos()) as f32
    }
}

fn noisy(cw: &[u8; 174], sigma: f32, rng: &mut Rng) -> [f32; 174] {
    let mut llr = [0f32; 174];
    for i in 0..174 {
        let x = if cw[i] == 1 { 1.0 } else { -1.0 };
        llr[i] = 2.0 * (x + sigma * rng.gauss()) / (sigma * sigma);
    }
    llr
}

#[test]
// Tests [@ANCHOR: ftx_osd_decode]
// Tests [@ANCHOR: ftx_code_rows]
fn osd_recovers_codewords_belief_propagation_cannot() {
    let mut rng = Rng(7);
    let bits = pack77("CQ K1ABC FN42").unwrap();
    let cw = ldpc::encode174(&bits);
    let (mut bp, mut osd) = (0, 0);
    for _ in 0..60 {
        let llr = noisy(&cw, 0.85, &mut rng);
        bp += (ldpc::bp_decode(&llr, 50) == Some(bits)) as u32;
        if let Some((m, frac)) = ldpc::osd_decode(&llr, 2) {
            assert!(frac < 0.5);
            osd += (m == bits) as u32;
        }
    }
    eprintln!("bp {bp}, osd {osd} of 60");
    assert!(osd >= bp + 10, "bp {bp}, osd {osd}");
}

#[test]
// Tests [@ANCHOR: ftx_osd_decode]
fn osd_of_noise_rarely_passes_and_is_never_close() {
    let mut rng = Rng(11);
    let mut tight = 0;
    for _ in 0..200 {
        let mut llr = [0f32; 174];
        for l in llr.iter_mut() {
            *l = 4.0 * rng.gauss();
        }
        if let Some((_, frac)) = ldpc::osd_decode(&llr, 2) {
            tight += (frac < 0.07) as u32;
        }
    }
    assert_eq!(tight, 0);
}

#[test]
// Tests [@ANCHOR: ftx_osd_decode]
fn osd_of_zero_llrs_is_none() {
    assert!(ldpc::osd_decode(&[0.0; 174], 2).is_none());
}
