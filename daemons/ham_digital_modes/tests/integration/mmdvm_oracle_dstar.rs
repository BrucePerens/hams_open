// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our D-STAR modem against MMDVM's, over 24 kHz baseband, both directions (test oracle only, run as a separate
//! program: tools/mmdvm_oracle). Set MMDVM_ORACLE_DIR to the build dir holding mmdvm_dstar; without it the tests
//! print a notice and pass.
use ham_digital_modes::dstar::DStarHeader;
use ham_digital_modes::dstar_frame::{
    dstar_receive, dstar_transmission_bits, DStarFrame, DStarRxEvent, DSTAR_DATA_SYNC,
};
use ham_digital_modes::dstar_gmsk::{dstar_gmsk_demod, dstar_gmsk_modulate};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const RATE: f32 = 24000.0;
/// MMDVM's own transmit peak at its default level.
const PEAK: f32 = 420.0;
/// Two superframes and part of a third.
const FRAMES: usize = 50;

fn oracle() -> Option<PathBuf> {
    let Ok(dir) = std::env::var("MMDVM_ORACLE_DIR") else {
        eprintln!("MMDVM_ORACLE_DIR not set: MMDVM source not fetched (tools/mmdvm_oracle/build.sh), test skipped");
        return None;
    };
    Some(PathBuf::from(dir).join("mmdvm_dstar"))
}

fn run(program: &PathBuf, mode: &str, input: Vec<u8>) -> Vec<u8> {
    let mut child = Command::new(program)
        .arg(mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run mmdvm_dstar");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    out.stdout
}

fn header() -> DStarHeader {
    DStarHeader {
        flags: [0; 3],
        rpt2: "K6BP   G".into(),
        rpt1: "K6BP   B".into(),
        ur_call: "CQCQCQ".into(),
        my_call: "K6BP".into(),
        my_call_suffix: "TEST".into(),
    }
}

fn frames() -> Vec<DStarFrame> {
    let mut seed = 1u32;
    let mut random = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    (0..FRAMES)
        .map(|i| DStarFrame {
            ambe: std::array::from_fn(|_| random()),
            slow_data: if i % 21 == 0 {
                DSTAR_DATA_SYNC
            } else {
                std::array::from_fn(|_| random())
            },
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_modulate]
// Tests [@ANCHOR: ham_digital_modes:dstar_transmission_bits]
fn mmdvm_receives_our_header_and_voice_bit_exactly() {
    let Some(program) = oracle() else { return };
    let (header, frames) = (header(), frames());
    let bits = dstar_transmission_bits(&header, &frames).unwrap();
    // Centred, and with a receiver off frequency by about a tenth of the deviation either way.
    for offset in [0.0f32, 40.0, -40.0] {
        // Silence after the end pattern pushes it through the receive filter.
        let pcm: Vec<u8> = dstar_gmsk_modulate(&bits, RATE)
            .into_iter()
            .chain(std::iter::repeat_n(0.0, 2400))
            .flat_map(|v| ((v * PEAK + offset) as i16).to_le_bytes())
            .collect();
        let got = String::from_utf8(run(&program, "rx", pcm)).unwrap();
        let mut want = format!("H {}\n", hex(&header.pack_with_fcs().unwrap()));
        for f in &frames {
            want += &format!("D {}{}\n", hex(&f.ambe), hex(&f.slow_data));
        }
        want += "E \n";
        assert_eq!(got, want, "offset {offset}");
    }
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:dstar_gmsk_demod]
// Tests [@ANCHOR: ham_digital_modes:dstar_receive]
fn we_receive_mmdvm_header_and_voice_bit_exactly() {
    let Some(program) = oracle() else { return };
    let (header, frames) = (header(), frames());
    let mut script = format!("H {}\n", hex(&header.pack_with_fcs().unwrap()));
    for f in &frames {
        script += &format!("D {}{}\n", hex(&f.ambe), hex(&f.slow_data));
    }
    script += "E\n";
    let samples: Vec<f32> = run(&program, "tx", script.into_bytes())
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| f32::from(i16::from_le_bytes(c)))
        .collect();
    let mut want = vec![DStarRxEvent::Header(header)];
    want.extend(
        frames
            .iter()
            .enumerate()
            .map(|(i, &frame)| DStarRxEvent::Frame {
                seq: (i % 21) as u8,
                frame,
            }),
    );
    want.push(DStarRxEvent::End);
    assert_eq!(dstar_receive(&dstar_gmsk_demod(&samples, RATE)), want);
}
