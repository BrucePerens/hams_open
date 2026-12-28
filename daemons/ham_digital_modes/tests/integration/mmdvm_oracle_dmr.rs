// SPDX-License-Identifier: AGPL-3.0-or-later
//! MMDVM's DMR simplex transmitter into our 4FSK demodulator, over 24 kHz baseband (test oracle only, run as a
//! separate program: tools/mmdvm_oracle). One direction only: we have no DMR modulator. Set MMDVM_ORACLE_DIR to the
//! build dir holding mmdvm_dmr; without it the test prints a notice and passes.
use ham_digital_modes::dmr_burst::{dmr_sync_detect, DmrSync};
use ham_digital_modes::dmr_demod::dmr_demod;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The sync words of ETSI TS 102 361-1 for bursts from a mobile and from a base station.
const SYNC_WORDS: [(DmrSync, u64); 4] = [
    (DmrSync::MsAudio, 0x7F7D_5DD5_7DFD),
    (DmrSync::MsData, 0xD5D7_F77F_D757),
    (DmrSync::BsAudio, 0x755F_D7DF_75F7),
    (DmrSync::BsData, 0xDFF5_7D75_DF5D),
];
const BURSTS: usize = 40;

/// Random payload with a sync word in bits 108 to 155.
fn bursts() -> Vec<(DmrSync, [u8; 33])> {
    let mut seed = 1u32;
    (0..BURSTS)
        .map(|i| {
            let mut b: [u8; 33] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            });
            let (kind, word) = SYNC_WORDS[i % 4];
            for k in 0..48 {
                let (at, bit) = (108 + k, (word >> (47 - k) & 1) as u8);
                b[at / 8] = b[at / 8] & !(0x80 >> (at % 8)) | bit << (7 - at % 8);
            }
            (kind, b)
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:dmr_demod]
fn we_receive_mmdvm_bursts_bit_exactly() {
    let Ok(dir) = std::env::var("MMDVM_ORACLE_DIR") else {
        eprintln!("MMDVM_ORACLE_DIR not set: MMDVM source not fetched (tools/mmdvm_oracle/build.sh), test skipped");
        return;
    };
    let bursts = bursts();
    let script: String = bursts
        .iter()
        .map(|(_, b)| {
            let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
            format!("B {hex}\n")
        })
        .collect();
    let mut child = Command::new(PathBuf::from(dir).join("mmdvm_dmr"))
        .arg("tx")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run mmdvm_dmr");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(script.as_bytes()));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    let samples: Vec<f32> = out
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| f32::from(i16::from_le_bytes(c)))
        .collect();
    let got: Vec<(DmrSync, [u8; 33])> = dmr_demod(&samples, 24000.0)
        .into_iter()
        .map(|f| (f.sync, f.bytes))
        .collect();
    assert_eq!(got, bursts);
    assert!(got.iter().all(|(s, b)| dmr_sync_detect(b) == Some(*s)));
}
