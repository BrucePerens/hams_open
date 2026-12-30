// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our NXDN coding against MMDVMHost's, and our modem against MMDVM's over 24 kHz baseband, both directions (test
//! oracles only, run as separate programs: tools/mmdvm_oracle). Set MMDVM_ORACLE_DIR to the build dir holding
//! mmdvm_nxdn and mmdvmhost_nxdn; without it the tests print a notice and pass.
use ham_digital_modes::nxdn_c4fm::{nxdn_c4fm_demodulate, nxdn_c4fm_modulate};
use ham_digital_modes::nxdn_frame::*;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const RATE: f32 = 24000.0;
/// Sample units per hertz of deviation.
const SCALE: f32 = 0.8;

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

/// A random frame and the request that makes MMDVMHost build the same.
fn random(seed: &mut u32, kind: usize) -> ([u8; NXDN_FRAME_LEN], String) {
    let [rfct, functional, out, ran, structure, d2, d1, d0] = bytes::<8>(seed);
    let lich = NxdnLich {
        channel_type: rfct & 3,
        functional: [0, 2, 3][usize::from(functional % 3)],
        option: 0,
        outbound: out & 1 != 0,
    };
    let (ran, structure) = (ran & 0x3f, structure & 3);
    if kind % 5 == 4 {
        let data: [u8; 22] = bytes(seed);
        let frame = nxdn_frame(lich, &NxdnBody::UserData(Some((ran, structure, data))));
        let request = format!(
            "U {} {} {ran} {structure} {}",
            lich.channel_type,
            u8::from(lich.outbound),
            hex(&data)
        );
        return (frame, request);
    }
    // The four combinations of voice and control halves.
    let mut option = 0;
    let mut words = Vec::new();
    let halves = [0, 1].map(|h| {
        if (kind % 5) & (2 >> h) != 0 {
            let voice: [u8; 18] = bytes(seed);
            option |= 2 >> h;
            words.push(format!("V{}", hex(&voice)));
            NxdnHalf::Voice(voice)
        } else {
            let message: [u8; 10] = bytes(seed);
            words.push(format!("C{}", hex(&message)));
            NxdnHalf::Control(Some(message))
        }
    });
    let data = u32::from_be_bytes([0, d2, d1, d0]) & 0x3_ffff;
    let sacch = Some(NxdnSacch {
        ran,
        structure,
        data,
    });
    let frame = nxdn_frame(lich, &NxdnBody::Traffic { sacch, halves });
    let request = format!(
        "T {} {} {option} {} {ran} {structure} {:06x} {}",
        lich.channel_type,
        lich.functional,
        u8::from(lich.outbound),
        data << 6,
        words.join(" ")
    );
    (frame, request)
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:nxdn_frame_build]
fn our_frames_are_mmdvmhosts_bit_for_bit() {
    let Some(program) = oracle("mmdvmhost_nxdn") else {
        return;
    };
    let mut seed = 3u32;
    let (frames, requests): (Vec<_>, Vec<_>) = (0..200).map(|k| random(&mut seed, k)).unzip();
    let script: String = requests.iter().map(|r| format!("{r}\n")).collect();
    let out = String::from_utf8(run(&program, &[], script.into_bytes())).unwrap();
    let theirs: Vec<&str> = out.lines().collect();
    assert_eq!(theirs.len(), frames.len());
    for ((ours, theirs), request) in frames.iter().zip(&theirs).zip(&requests) {
        let mut ours = *ours;
        if request.starts_with('U') {
            // MMDVMHost's user data encoder reads its three last tail bits past the end of its buffer, so the air
            // bits that depend on them (the last of the last five interleaver columns) are whatever its stack held.
            // Ours encodes the zero tail; take theirs for those five bits.
            for bit in [267, 296, 325, 354, 383] {
                let mask = 0x80u8 >> (bit % 8);
                let byte = u8::from_str_radix(&theirs[bit / 8 * 2..bit / 8 * 2 + 2], 16).unwrap();
                ours[bit / 8] = (ours[bit / 8] & !mask) | (byte & mask);
            }
        }
        assert_eq!(&hex(&ours), theirs, "{request}");
    }
}

fn call() -> Vec<[u8; NXDN_FRAME_LEN]> {
    let mut seed = 11u32;
    (0..25).map(|k| random(&mut seed, k).0).collect()
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:nxdn_c4fm_modulate]
fn mmdvm_receives_our_frames_bit_exactly() {
    let Some(program) = oracle("mmdvm_nxdn") else {
        return;
    };
    let frames = call();
    // Centred, and with a receiver off frequency by 80 Hz either way.
    for offset in [0.0f32, 80.0, -80.0] {
        let pcm: Vec<u8> = std::iter::repeat_n(0.0, 4800)
            .chain(nxdn_c4fm_modulate(&frames, RATE))
            .chain(std::iter::repeat_n(0.0, 4800))
            .flat_map(|v| (((v + offset) * SCALE) as i16).to_le_bytes())
            .collect();
        let got = String::from_utf8(run(&program, &["rx"], pcm)).unwrap();
        let got: Vec<&str> = got.lines().filter(|l| l.starts_with('N')).collect();
        let want: Vec<String> = frames.iter().map(|f| format!("N {}", hex(f))).collect();
        // Its receiver confirms on a second sync word, so it may start at the second frame.
        let skipped = usize::from(got.first() != Some(&want[0].as_str()));
        assert!(
            got.len() >= want.len() - skipped,
            "offset {offset}: {}",
            got.len()
        );
        assert_eq!(
            got[..want.len() - skipped],
            want[skipped..],
            "offset {offset}"
        );
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:nxdn_c4fm_demodulate]
fn we_receive_mmdvm_frames_bit_exactly() {
    let Some(program) = oracle("mmdvm_nxdn") else {
        return;
    };
    let frames = call();
    let script: String = frames.iter().map(|f| format!("N {}\n", hex(f))).collect();
    let samples: Vec<f32> = run(&program, &["tx"], script.into_bytes())
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| f32::from(i16::from_le_bytes(c)))
        .collect();
    let got: Vec<String> = nxdn_c4fm_demodulate(&samples, RATE)
        .iter()
        .map(|f| hex(&f.bytes))
        .collect();
    let want: Vec<String> = frames.iter().map(|f| hex(f)).collect();
    assert_eq!(got, want);
}
