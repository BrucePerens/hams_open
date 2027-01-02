// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our Project 25 coding against MMDVMHost's, and our C4FM modem against MMDVM's over 24 kHz baseband, both
//! directions (test oracles only, run as separate programs: tools/mmdvm_oracle). Set MMDVM_ORACLE_DIR to the build
//! dir holding mmdvm_p25 and mmdvmhost_p25; without it the tests print a notice and pass.
use ham_digital_modes::p25_c4fm::{p25_c4fm_demodulate, p25_c4fm_modulate};
use ham_digital_modes::p25_frame::*;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const RATE: f32 = 24000.0;
/// Sample units per hertz of deviation.
const SCALE: f32 = 0.5;
const NAC: u16 = 0x293;

fn oracle(name: &str) -> Option<PathBuf> {
    let Ok(dir) = std::env::var("MMDVM_ORACLE_DIR") else {
        eprintln!("MMDVM_ORACLE_DIR not set: MMDVM source not fetched (tools/mmdvm_oracle/build.sh), test skipped");
        return None;
    };
    Some(PathBuf::from(dir).join(name))
}

fn run(program: &PathBuf, args: &[&str], input: Vec<u8>) -> Vec<u8> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run the oracle");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    out.stdout
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Deterministic pseudo-random bytes.
fn bytes<const N: usize>(seed: &mut u32) -> [u8; N] {
    std::array::from_fn(|_| {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (*seed >> 24) as u8
    })
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:p25_header_frame]
// Tests [@ANCHOR: ham_digital_modes:p25_ldu1_frame]
// Tests [@ANCHOR: ham_digital_modes:p25_ldu2_frame]
// Tests [@ANCHOR: ham_digital_modes:p25_terminator_frame]
fn our_data_units_are_mmdvmhosts_bit_for_bit() {
    let Some(program) = oracle("mmdvmhost_p25") else {
        return;
    };
    let mut seed = 7u32;
    let silent = [[0u8; 18]; 9];
    let mut script = String::new();
    let mut ours = Vec::new();
    for _ in 0..50 {
        let [nh, nl, mfid, alg, k1, k0, t1, t0, s2, s1, s0, emergency] = bytes::<12>(&mut seed);
        let nac = u16::from_be_bytes([nh, nl]) & 0xfff;
        let mi: [u8; 9] = bytes(&mut seed);
        let (kid, tg) = (u16::from_be_bytes([k1, k0]), u16::from_be_bytes([t1, t0]));
        let source = u32::from_be_bytes([0, s2, s1, s0]);
        let emergency = emergency & 1 != 0;

        script += &format!("H {nac} {} {mfid} {alg} {kid} {tg}\n", hex(&mi));
        let header = P25Header {
            message_indicator: mi,
            manufacturer: mfid,
            algorithm: alg,
            key_id: kid,
            talkgroup: tg,
        };
        ours.push(hex(&p25_header_frame(nac, &header)));

        script += &format!("1 {nac} {} {tg} {source}\n", u8::from(emergency));
        let lc = p25_group_call(tg, source, emergency);
        ours.push(hex(&p25_ldu1_frame(nac, &lc, &silent, [0, 0])));

        script += &format!("2 {nac} {} {alg} {kid}\n", hex(&mi));
        let es = P25EncryptionSync {
            message_indicator: mi,
            algorithm: alg,
            key_id: kid,
        };
        ours.push(hex(&p25_ldu2_frame(nac, &es, &silent, [0, 0])));

        script += &format!("T {nac}\n");
        ours.push(hex(&p25_terminator_frame(nac)));
    }
    let out = String::from_utf8(run(&program, &[], script.into_bytes())).unwrap();
    let theirs: Vec<&str> = out.lines().collect();
    assert_eq!(theirs.len(), ours.len());
    for (i, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(ours, theirs, "unit {i} (header, LDU1, LDU2, terminator)");
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:p25_tsbk_frame]
// Tests [@ANCHOR: ham_digital_modes:p25_trellis_encode]
fn our_trunking_units_are_mmdvmhosts_bit_for_bit() {
    let Some(program) = oracle("mmdvmhost_p25") else {
        return;
    };
    let mut seed = 11u32;
    let mut script = String::new();
    let mut ours = Vec::new();
    for _ in 0..200 {
        let [first, manufacturer] = bytes::<2>(&mut seed);
        let block = P25Tsbk {
            last_block: first & 0x80 != 0,
            protected: first & 0x40 != 0,
            opcode: first & 0x3f,
            manufacturer,
            arguments: bytes(&mut seed),
        };
        script += &format!(
            "B {NAC} {first:02x}{manufacturer:02x}{}\n",
            hex(&block.arguments)
        );
        ours.push(hex(&p25_tsbk_frame(NAC, &block)));
    }
    let out = String::from_utf8(run(&program, &[], script.into_bytes())).unwrap();
    assert_eq!(out.lines().collect::<Vec<_>>(), ours);
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:p25_lsd_encode]
fn mmdvmhost_leaves_our_low_speed_data_alone() {
    let Some(program) = oracle("mmdvmhost_p25") else {
        return;
    };
    let silent = [[0u8; 18]; 9];
    let lc = p25_group_call(1, 2, false);
    let units: Vec<String> = (0..=255u8)
        .map(|d| hex(&p25_ldu1_frame(NAC, &lc, &silent, [d, !d])))
        .collect();
    let script: String = units.iter().map(|u| format!("S {u}\n")).collect();
    let out = String::from_utf8(run(&program, &[], script.into_bytes())).unwrap();
    assert_eq!(out.lines().collect::<Vec<_>>(), units);
}

/// A header, then superframes of alternating link data units, then the terminator.
fn call() -> Vec<Vec<u8>> {
    let mut seed = 1u32;
    let header = P25Header {
        algorithm: 0x80,
        talkgroup: 9,
        ..Default::default()
    };
    let lc = p25_group_call(9, 3_106_001, false);
    let es = P25EncryptionSync {
        algorithm: 0x80,
        ..Default::default()
    };
    let mut units = vec![p25_header_frame(NAC, &header).to_vec()];
    for _ in 0..4 {
        let voice: [[u8; 18]; 9] = std::array::from_fn(|_| bytes(&mut seed));
        units.push(p25_ldu1_frame(NAC, &lc, &voice, bytes(&mut seed)).to_vec());
        let voice: [[u8; 18]; 9] = std::array::from_fn(|_| bytes(&mut seed));
        units.push(p25_ldu2_frame(NAC, &es, &voice, bytes(&mut seed)).to_vec());
    }
    units.push(p25_terminator_frame(NAC).to_vec());
    units
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:p25_c4fm_modulate]
fn mmdvm_receives_our_call_bit_exactly() {
    let Some(program) = oracle("mmdvm_p25") else {
        return;
    };
    let units = call();
    let slices: Vec<&[u8]> = units.iter().map(Vec::as_slice).collect();
    // Centred, and with a receiver off frequency by 150 Hz either way.
    for offset in [0.0f32, 150.0, -150.0] {
        let pcm: Vec<u8> = std::iter::repeat_n(0.0, 2400)
            .chain(p25_c4fm_modulate(&slices, RATE))
            .chain(std::iter::repeat_n(0.0, 4800))
            .flat_map(|v| (((v + offset) * SCALE) as i16).to_le_bytes())
            .collect();
        let got = String::from_utf8(run(&program, &["rx"], pcm)).unwrap();
        let got: Vec<&str> = got.lines().filter(|l| l.starts_with('P')).collect();
        // Its receiver reports the header and the link data units; it looks for a terminator only as a first unit.
        let want: Vec<String> = units[..units.len() - 1]
            .iter()
            .map(|u| format!("P {}", hex(u)))
            .collect();
        assert!(got.len() >= want.len(), "offset {offset}: {}", got.len());
        assert_eq!(got[..want.len()], want[..], "offset {offset}");
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:p25_c4fm_demodulate]
fn we_receive_mmdvm_call_bit_exactly() {
    let Some(program) = oracle("mmdvm_p25") else {
        return;
    };
    let units = call();
    let script: String = units.iter().map(|u| format!("P {}\n", hex(u))).collect();
    let samples: Vec<f32> = run(&program, &["tx"], script.into_bytes())
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| f32::from(i16::from_le_bytes(c)))
        .collect();
    let got: Vec<Vec<u8>> = p25_c4fm_demodulate(&samples, RATE)
        .into_iter()
        .map(|f| f.bytes)
        .collect();
    assert_eq!(got.len(), units.len());
    for (i, (g, u)) in got.iter().zip(&units).enumerate() {
        assert_eq!(hex(g), hex(u), "unit {i}");
    }
}
