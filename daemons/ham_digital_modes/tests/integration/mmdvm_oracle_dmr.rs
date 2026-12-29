// SPDX-License-Identifier: AGPL-3.0-or-later
//! MMDVM's DMR simplex transmitter into our 4FSK demodulator, and our modulator into MMDVM's simplex receiver, over
//! 24 kHz baseband (test oracle only, run as a separate program: tools/mmdvm_oracle). Set MMDVM_ORACLE_DIR to the
//! build dir holding mmdvm_dmr; without it the tests print a notice and pass.
use ham_digital_modes::dmr_burst::{dmr_sync_detect, DmrSync};
use ham_digital_modes::dmr_demod::dmr_demod;
use ham_digital_modes::dmr_fec::GOLAY_20_8;
use ham_digital_modes::dmr_mod::dmr_modulate;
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

/// Overwrite `len` bits of a burst from bit `at` with the low bits of `value`, most significant first.
fn put(b: &mut [u8; 33], at: usize, len: usize, value: u64) {
    for k in 0..len {
        let (i, bit) = (at + k, (value >> (len - 1 - k) & 1) as u8);
        b[i / 8] = b[i / 8] & !(0x80 >> (i % 8)) | bit << (7 - i % 8);
    }
}

/// One call as a mobile sends it, each burst with the control byte MMDVM should report for it: voice LC header, three
/// voice superframes (burst A carries the voice sync, B to F do not) and the terminator. Colour code 1.
fn call() -> Vec<(u8, [u8; 33])> {
    let mut payload = bursts().into_iter().map(|(_, b)| b).cycle();
    let mut data = |kind: u32| {
        let mut b = payload.next().unwrap();
        let slot_type = u64::from(GOLAY_20_8.encode(1 << 4 | kind));
        put(&mut b, 98, 10, slot_type >> 10);
        put(&mut b, 156, 10, slot_type);
        put(&mut b, 108, 48, SYNC_WORDS[1].1);
        (0x40 | kind as u8, b)
    };
    let header = data(1);
    let terminator = data(2);
    let mut out = vec![header];
    for (i, (_, mut b)) in bursts().into_iter().take(18).enumerate() {
        // The random payload of `bursts` has a sync word; B to F get something else there.
        let n = (i % 6) as u8;
        let centre = if n == 0 {
            SYNC_WORDS[0].1
        } else {
            0x0123_4567_89AB + i as u64
        };
        put(&mut b, 108, 48, centre);
        out.push((if n == 0 { 0x20 } else { n }, b));
    }
    out.push(terminator);
    out
}

#[test]
// Tests [@ANCHOR: ham_digital_modes:dmr_modulate]
fn mmdvm_receives_our_bursts_bit_exactly() {
    let Ok(dir) = std::env::var("MMDVM_ORACLE_DIR") else {
        eprintln!("MMDVM_ORACLE_DIR not set: MMDVM source not fetched (tools/mmdvm_oracle/build.sh), test skipped");
        return;
    };
    let call = call();
    // A simplex transmitter uses every other 30 ms slot.
    let mut slots = vec![None];
    for (_, b) in &call {
        slots.extend([Some(*b), None]);
    }
    slots.push(None);
    // 4 units per hertz: the outer deviation is near the level of MMDVM's own transmitter.
    let pcm: Vec<u8> = dmr_modulate(&slots, 24000.0)
        .into_iter()
        .flat_map(|hz| ((hz * 4.0) as i16).to_le_bytes())
        .collect();
    let mut child = Command::new(PathBuf::from(dir).join("mmdvm_dmr"))
        .arg("rx")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run mmdvm_dmr");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&pcm));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    let got = String::from_utf8(out.stdout).unwrap();
    let want: String = call
        .iter()
        .map(|(control, b)| {
            let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
            format!("M {control:02x}{hex}\n")
        })
        .collect();
    assert_eq!(got, want);
}
