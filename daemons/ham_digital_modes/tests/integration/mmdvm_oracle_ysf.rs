// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our System Fusion C4FM modem against MMDVM's, over 24 kHz baseband, both directions (test oracle only, run as a
//! separate program: tools/mmdvm_oracle). Set MMDVM_ORACLE_DIR to the build dir holding mmdvm_ysf; without it the
//! tests print a notice and pass.
use ham_digital_modes::ysf_c4fm::{ysf_c4fm_demodulate, ysf_c4fm_modulate};
use ham_digital_modes::ysf_fich::YsfFich;
use ham_digital_modes::ysf_frame::{YsfFrame, YSF_FRAME_LEN};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const RATE: f32 = 24000.0;
/// Sample units per hertz of deviation: MMDVM transmits its outer symbols (2700 Hz) at about this level.
const SCALE: f32 = 0.3;
const FRAMES: usize = 20;

fn oracle() -> Option<PathBuf> {
    let Ok(dir) = std::env::var("MMDVM_ORACLE_DIR") else {
        eprintln!("MMDVM_ORACLE_DIR not set: MMDVM source not fetched (tools/mmdvm_oracle/build.sh), test skipped");
        return None;
    };
    Some(PathBuf::from(dir).join("mmdvm_ysf"))
}

fn run(program: &PathBuf, mode: &str, input: Vec<u8>) -> Vec<u8> {
    let mut child = Command::new(program)
        .arg(mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run mmdvm_ysf");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    out.stdout
}

fn frames() -> Vec<[u8; YSF_FRAME_LEN]> {
    let mut seed = 1u32;
    (0..FRAMES)
        .map(|i| {
            let mut fich = YsfFich::default();
            fich.set_dgid(7);
            fich.set_frame_number(i as u8 % 8);
            let mut blocks = [[0u8; 18]; 5];
            for b in blocks.iter_mut().flatten() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *b = (seed >> 24) as u8;
            }
            YsfFrame {
                fich_air: fich.encode_air(),
                blocks,
            }
            .to_bytes()
        })
        .collect()
}

fn line(bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("Y {hex}")
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_modulate]
fn mmdvm_receives_our_frames_bit_exactly() {
    let Some(program) = oracle() else { return };
    let frames = frames();
    // Centred, and with a receiver off frequency by 200 Hz either way.
    for offset in [0.0f32, 200.0, -200.0] {
        let pcm: Vec<u8> = ysf_c4fm_modulate(&frames, RATE)
            .into_iter()
            .chain(std::iter::repeat_n(0.0, 2400))
            .flat_map(|v| (((v + offset) * SCALE) as i16).to_le_bytes())
            .collect();
        let got = String::from_utf8(run(&program, "rx", pcm)).unwrap();
        let got: Vec<&str> = got.lines().collect();
        let want: Vec<String> = frames.iter().map(|f| line(f)).collect();
        // What it makes of the silence afterwards is not compared.
        assert!(got.len() >= FRAMES, "offset {offset}: {} lines", got.len());
        assert_eq!(got[..FRAMES], want[..], "offset {offset}");
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:ysf_c4fm_demodulate]
fn we_receive_mmdvm_frames_bit_exactly() {
    let Some(program) = oracle() else { return };
    let frames = frames();
    let script: String = frames.iter().map(|f| line(f) + "\n").collect();
    let samples: Vec<f32> = run(&program, "tx", script.into_bytes())
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| f32::from(i16::from_le_bytes(c)))
        .collect();
    let got: Vec<[u8; YSF_FRAME_LEN]> = ysf_c4fm_demodulate(&samples, RATE)
        .into_iter()
        .map(|f| f.bytes)
        .collect();
    assert_eq!(got, frames);
}
