// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fano decoder tests: noiseless, noisy soft decisions at a few signal-to-noise ratios, and pure noise (docs/references/JT9_SPEC.md).
use ham_digital_modes::fano::fano_decode;
use ham_digital_modes::jt_code::convolutional_encode;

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

fn message(rng: &mut Rng) -> [u8; 12] {
    let mut m = [0u8; 12];
    for v in m.iter_mut() {
        *v = (rng.next() % 64) as u8;
    }
    m
}

/// Log odds for the code bits sent as +-1 with Gaussian noise at `eb_n0_db` (rate 1/2, so noise variance is 1 / (Eb/N0)).
fn noisy(bits: &[u8; 206], eb_n0_db: f64, rng: &mut Rng) -> [f32; 206] {
    let var = 1.0 / 10f64.powf(eb_n0_db / 10.0);
    let mut out = [0f32; 206];
    for (i, &b) in bits.iter().enumerate() {
        let y = if b == 1 { 1.0 } else { -1.0 } + var.sqrt() * rng.gauss();
        out[i] = (2.0 * y / var) as f32;
    }
    out
}

#[test]
// Tests [@ANCHOR: fano_decode]
fn noiseless_bits_decode_in_one_pass() {
    let mut rng = Rng(11);
    for _ in 0..5 {
        let m = message(&mut rng);
        let llr: [f32; 206] = std::array::from_fn(|i| {
            if convolutional_encode(&m)[i] == 1 {
                8.0
            } else {
                -8.0
            }
        });
        let (got, cycles) = fano_decode(&llr, 1.0, 100_000).unwrap();
        assert_eq!(got, m);
        assert_eq!(cycles, 103, "no backing up on a clean path");
    }
}

#[test]
// Tests [@ANCHOR: fano_decode]
// Tests [@ANCHOR: ham_digital_modes:fano_llr_bit_metric]
fn soft_decisions_decode_at_5_3_and_1_db() {
    let mut rng = Rng(5);
    for (snr, need) in [(5.0, 20), (3.0, 19), (1.0, 17)] {
        let mut good = 0;
        let mut wrong = 0;
        for _ in 0..20 {
            let m = message(&mut rng);
            let llr = noisy(&convolutional_encode(&m), snr, &mut rng);
            match fano_decode(&llr, 1.0, 200_000) {
                Some((got, _)) if got == m => good += 1,
                Some(_) => wrong += 1,
                None => {}
            }
        }
        println!("Eb/N0 {snr} dB: {good}/20 right, {wrong} wrong");
        assert!(good >= need, "{snr} dB: {good} of 20");
        assert_eq!(wrong, 0);
    }
}

#[test]
// Tests [@ANCHOR: fano_decode]
fn pure_noise_does_not_decode() {
    let mut rng = Rng(99);
    for _ in 0..5 {
        let llr: [f32; 206] = std::array::from_fn(|_| (2.0 * rng.gauss()) as f32);
        assert!(fano_decode(&llr, 1.0, 50_000).is_none());
    }
}
