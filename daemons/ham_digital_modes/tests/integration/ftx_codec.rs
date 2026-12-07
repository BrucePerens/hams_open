// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8/FT4 shared codec tests against golden values produced by WSJT-X (the oracle, see
//! tools/ftx_oracle): 77-bit packing, text round trip, FT8 tones (which exercise CRC-14 and the
//! LDPC encoder), plus belief-propagation decoding.
use ham_digital_modes::ftx::hash::Hashes;
use ham_digital_modes::ftx::message::unpack77_with;
use ham_digital_modes::ftx::{self, crc, ldpc, message, pack77, unpack77};
use std::process::Command;

struct Golden {
    msg: String,
    sent: String,
    bits: [u8; 77],
    ft8: Vec<u8>,
}

const BAD: &str = "*** bad message ***";

fn golden() -> Vec<Golden> {
    include_str!("../ftx_data/oracle_golden.txt")
        .lines()
        .filter(|l| !l.contains(BAD))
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
// Tests [@ANCHOR: ftx_pack_dxpedition]
// Tests [@ANCHOR: ftx_pack_field_day]
// Tests [@ANCHOR: ftx_pack_telemetry]
// Tests [@ANCHOR: ftx_pack_rtty]
// Tests [@ANCHOR: ftx_pack_nonstandard]
// Tests [@ANCHOR: ftx_pack_eu_vhf]
// Tests [@ANCHOR: ftx_is_hash_token]
// Tests [@ANCHOR: ftx_hash_c28]
// Tests [@ANCHOR: ftx_call_slot]
// Tests [@ANCHOR: ftx_lower_c28]
// Tests [@ANCHOR: ftx_parse_uint]
// Tests [@ANCHOR: ftx_grid6_index]
// Tests [@ANCHOR: ftx_c11_n58]
// Tests [@ANCHOR: ftx_hash_inner]
// Tests [@ANCHOR: ftx_is_standard_call]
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
// Tests [@ANCHOR: ftx_unpack_call28_with]
// Tests [@ANCHOR: ftx_unpack_exchange]
// Tests [@ANCHOR: ftx_unpack_free_text]
// Tests [@ANCHOR: ftx_unpack_dxpedition]
// Tests [@ANCHOR: ftx_unpack_field_day]
// Tests [@ANCHOR: ftx_unpack_standard]
// Tests [@ANCHOR: ftx_unpack_rtty]
// Tests [@ANCHOR: ftx_unpack_nonstandard]
// Tests [@ANCHOR: ftx_unpack_eu_vhf]
// Tests [@ANCHOR: ftx_grid6_text]
// Tests [@ANCHOR: ftx_snr_text]
// Tests [@ANCHOR: ftx_real_call]
fn unpacking_returns_the_message_wsjtx_would_send() {
    for g in golden() {
        // The calls of the message are known, as they are to WSJT-X after it sent them.
        let mut h = Hashes::default();
        for w in g.msg.split(' ') {
            h.save(w);
        }
        assert_eq!(
            unpack77_with(&g.bits, &mut h).as_deref(),
            Some(g.sent.as_str()),
            "{}",
            g.msg
        );
    }
}

#[test]
// Tests [@ANCHOR: ftx_unpack77_with]
fn messages_wsjtx_refuses_do_not_round_trip() {
    let bad: Vec<&str> = include_str!("../ftx_data/oracle_golden.txt")
        .lines()
        .filter(|l| l.contains(BAD))
        .map(|l| l.split('|').next().unwrap())
        .collect();
    assert!(bad.len() >= 2);
    for m in bad {
        assert!(
            pack77(m).and_then(|b| unpack77(&b)).is_none(),
            "{m} must not come out as a valid message"
        );
    }
}

#[test]
// Tests [@ANCHOR: ftx_hashes_save]
// Tests [@ANCHOR: ftx_hashes_get10]
// Tests [@ANCHOR: ftx_hashes_get12]
// Tests [@ANCHOR: ftx_hashes_get22]
// Tests [@ANCHOR: ftx_hash_call]
// Tests [@ANCHOR: ftx_call_n58]
// Tests [@ANCHOR: ftx_default]
// Tests [@ANCHOR: ftx_show]
fn hashes_resolve_calls_seen_before_and_only_those() {
    let mut h = Hashes::default();
    let hello = pack77("<K1ABC> W9XYZ -12").unwrap();
    // Nothing known yet: the hashed call shows as <...>.
    assert_eq!(
        unpack77_with(&hello, &mut h).as_deref(),
        Some("<...> W9XYZ -12")
    );
    // A later message from K1ABC teaches the table, and the earlier hash then resolves.
    let cq = pack77("CQ K1ABC FN42").unwrap();
    assert_eq!(unpack77_with(&cq, &mut h).as_deref(), Some("CQ K1ABC FN42"));
    assert_eq!(
        unpack77_with(&hello, &mut h).as_deref(),
        Some("<K1ABC> W9XYZ -12")
    );
    // The 12-bit hash of PA3XYZ and G4ABC/P collide; the one seen last wins.
    h.save("PA3XYZ");
    h.save("G4ABC/P");
    assert_eq!(
        h.get12(ham_digital_modes::ftx::hash::hash_call("PA3XYZ", 12).unwrap()),
        "<G4ABC/P>"
    );
    assert_eq!(h.get22(1), "<...>");
}

#[test]
fn over_long_hex_and_free_text_do_not_pack() {
    assert!(pack77("800000123456789ABC").is_none());
    assert!(pack77("FFFFFFFFFFFFFFFFFF").is_none());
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

/// Random 77-bit patterns of every supported type (i3, n3) go through WSJT-X's own unpacker
/// (tools/ftx_oracle `unpack_bits`, empty hash table) and ours: same text, and the same refusals.
/// Needs FT4_ORACLE_DIR (the oracle build directory).
#[test]
fn unpacking_random_bits_matches_wsjtx() {
    let Ok(dir) = std::env::var("FT4_ORACLE_DIR") else {
        eprintln!("FT4_ORACLE_DIR not set: random-bit oracle test skipped");
        return;
    };
    let mut seed = 0x1234_5678_9abc_def1u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut cases: Vec<[u8; 77]> = vec![];
    for (i3, n3) in [
        (0, 0),
        (0, 1),
        (0, 3),
        (0, 4),
        (0, 5),
        (1, 0),
        (2, 0),
        (3, 0),
        (4, 0),
        (5, 0),
    ] {
        for _ in 0..600 {
            let mut b = [0u8; 77];
            for v in b.iter_mut() {
                *v = (rnd() >> 33 & 1) as u8;
            }
            let tag = if i3 == 0 {
                (n3 << 3) | i3
            } else {
                ((rnd() % 8) << 3) | i3
            };
            for k in 0..3 {
                b[71 + k] = ((tag >> (5 - k)) & 1) as u8;
                b[74 + k] = ((tag >> (2 - k)) & 1) as u8;
            }
            // WSJT-X's legacy unpacker shows a hash of 0 as "<>" (its unset own-call hash); skip.
            if i3 == 5 && b[..12].iter().all(|&v| v == 0) {
                continue;
            }
            cases.push(b);
        }
    }
    let input: String = cases
        .iter()
        .map(|b| b.iter().map(|d| (b'0' + d) as char).collect::<String>() + "\n")
        .collect();
    let mut child = Command::new(format!("{dir}/unpack_bits"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    let theirs: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(theirs.len(), cases.len());
    let (mut agree, mut valid) = (0, 0);
    let mut bad = vec![];
    for (b, t) in cases.iter().zip(&theirs) {
        let ours = unpack77(b);
        let want = t.strip_prefix("1|");
        valid += want.is_some() as usize;
        if ours.as_deref() == want {
            agree += 1;
        } else if bad.len() < 10 {
            bad.push(format!(
                "{} ours {:?} wsjtx {:?}",
                b.iter().map(|d| d.to_string()).collect::<String>(),
                ours,
                t
            ));
        }
    }
    eprintln!("random bits: {agree}/{} agree, {valid} valid", cases.len());
    assert!(
        bad.is_empty(),
        "{} differ, first: {:#?}",
        cases.len() - agree,
        bad
    );
}

#[test]
// Tests [@ANCHOR: ftx_hash_call]
fn hash_call_refuses_widths_outside_one_to_32_bits() {
    use ham_digital_modes::ftx::hash::hash_call;
    // A width of 0 or over 64 used to overflow the shift and panic; over 32 does not fit the u32 result.
    for m in [0u32, 33, 64, 65, u32::MAX] {
        assert_eq!(hash_call("K1ABC", m), None, "m = {m}");
    }
    assert!(hash_call("K1ABC", 22).is_some_and(|h| h < 1 << 22));
    assert!(hash_call("K1ABC", 32).is_some());
}
