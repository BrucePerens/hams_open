// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8/FT4 shared codec tests against golden values produced by WSJT-X (the oracle, see
//! tools/ftx_oracle): 77-bit packing, text round trip, FT8 tones (which exercise CRC-14 and the
//! LDPC encoder), plus belief-propagation decoding.
use ham_digital_modes::ftx::{self, crc, ldpc, message, pack77, unpack77};

struct Golden {
    msg: String,
    sent: String,
    bits: [u8; 77],
    ft8: Vec<u8>,
}

fn golden() -> Vec<Golden> {
    include_str!("ftx_data/oracle_golden.txt")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            let digits = |s: &str| s.bytes().map(|c| c - b'0').collect::<Vec<u8>>();
            let mut bits = [0u8; 77];
            bits.copy_from_slice(&digits(f[2]));
            Golden {
                msg: f[0].into(),
                sent: f[1].into(),
                bits,
                ft8: digits(f[3]),
            }
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: ftx_pack77]
// Tests [@ANCHOR: ftx_pack_call28]
// Tests [@ANCHOR: ftx_call_field]
// Tests [@ANCHOR: ftx_grid_index]
// Tests [@ANCHOR: ftx_report]
// Tests [@ANCHOR: ftx_pack_standard]
// Tests [@ANCHOR: ftx_pack_free_text]
// Tests [@ANCHOR: ftx_put]
fn packing_matches_wsjtx_bit_for_bit() {
    for g in golden() {
        assert_eq!(pack77(&g.msg), Some(g.bits), "{}", g.msg);
    }
}

#[test]
// Tests [@ANCHOR: ftx_unpack77]
// Tests [@ANCHOR: ftx_unpack_call28]
// Tests [@ANCHOR: ftx_grid_text]
// Tests [@ANCHOR: ftx_get]
fn unpacking_returns_the_message_wsjtx_would_send() {
    for g in golden() {
        assert_eq!(
            unpack77(&g.bits).as_deref(),
            Some(g.sent.as_str()),
            "{}",
            g.msg
        );
    }
}

#[test]
// Tests [@ANCHOR: ftx_ft8_tones]
// Tests [@ANCHOR: ftx_encode174]
// Tests [@ANCHOR: ftx_generator]
// Tests [@ANCHOR: ftx_crc14]
fn ft8_tones_match_wsjtx() {
    for g in golden() {
        let t = ftx::ft8_tones(&g.msg).unwrap();
        assert_eq!(t.to_vec(), g.ft8, "{}", g.msg);
    }
}

#[test]
fn unsupported_or_invalid_text_does_not_pack() {
    for m in [
        "",
        "   ",
        "THIS TEXT IS WAY TOO LONG FOR FREE TEXT",
        "CQ K1ABC R FN42",
        "hello world!",
    ] {
        assert!(pack77(m).is_none(), "{m}");
    }
    // Lower case and repeated blanks are normalised.
    assert_eq!(pack77("cq  k1abc   fn42"), pack77("CQ K1ABC FN42"));
}

#[test]
fn call28_rejects_non_standard_calls() {
    for c in [
        "",
        "AB",
        "QRZ1AB",
        "K1ABCD",
        "PJ4/K1ABC",
        "K1AB1C",
        "HELLO",
        "123",
    ] {
        assert_eq!(message::pack_call28(c), None, "{c}");
    }
    assert!(message::pack_call28("K1ABC").is_some());
}

#[test]
// Tests [@ANCHOR: ftx_crc_ok]
fn crc_detects_a_flipped_bit() {
    let cw = ldpc::encode174(&pack77("CQ K1ABC FN42").unwrap());
    let mut b91 = [0u8; 91];
    b91.copy_from_slice(&cw[..91]);
    assert!(crc::crc_ok(&b91));
    b91[10] ^= 1;
    assert!(!crc::crc_ok(&b91));
}

#[test]
fn codeword_satisfies_every_parity_check() {
    // Systematic code: re-encoding the first 77 bits reproduces the whole codeword, and the BP
    // decoder accepts it with certain LLRs on the first iteration.
    let cw = ldpc::encode174(&pack77("K1ABC W9XYZ -12").unwrap());
    let mut llr = [0f32; 174];
    for i in 0..174 {
        llr[i] = if cw[i] == 1 { 8.0 } else { -8.0 };
    }
    assert_eq!(
        ldpc::bp_decode(&llr, 0).unwrap(),
        pack77("K1ABC W9XYZ -12").unwrap()
    );
}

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

#[test]
// Tests [@ANCHOR: ftx_bp_decode]
fn bp_decodes_noisy_codewords() {
    // BPSK with Es/N0 about 2 dB over the rate-0.52 code: BP should recover nearly all frames.
    let msgs = [
        "CQ K1ABC FN42",
        "K1ABC W9XYZ -12",
        "W9XYZ K1ABC R-09",
        "HELLO WORLD",
    ];
    let mut rng = Rng(7);
    let (mut ok, mut total) = (0, 0);
    for m in msgs {
        let bits = pack77(m).unwrap();
        let cw = ldpc::encode174(&bits);
        for _ in 0..25 {
            let sigma = 0.55f32;
            let mut llr = [0f32; 174];
            for i in 0..174 {
                let x = if cw[i] == 1 { 1.0 } else { -1.0 };
                llr[i] = 2.0 * (x + sigma * rng.gauss()) / (sigma * sigma);
            }
            total += 1;
            if ldpc::bp_decode(&llr, 50) == Some(bits) {
                ok += 1;
            }
        }
    }
    assert!(ok * 100 >= total * 95, "{ok}/{total}");
    // Pure noise never produces a CRC-valid codeword.
    for _ in 0..50 {
        let mut llr = [0f32; 174];
        for l in llr.iter_mut() {
            *l = 4.0 * rng.gauss();
        }
        assert!(ldpc::bp_decode(&llr, 30).is_none());
    }
}
