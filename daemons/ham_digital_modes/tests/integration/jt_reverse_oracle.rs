// SPDX-License-Identifier: AGPL-3.0-or-later
//! The reverse oracle direction for JT65, JT9 and JT4: WSJT-X's `jt9` program (test oracle only, run as a
//! binary) decodes audio made by our transmitters. Set WSJTX_JT9 to the path of `jt9`; without it the test
//! prints a notice and passes.
use ham_digital_modes::{jt4, jt65, jt9};
use std::path::Path;
use std::process::Command;

/// A one-minute receive file: the transmission starts at 1 s, in seeded white noise, `snr_db` in 2500 Hz.
fn write_wav(path: &Path, signal: &[f32], snr_db: f32) {
    let mut state = 1u64;
    let mut gauss = move || {
        let mut s = 0.0f32;
        for _ in 0..12 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s += (state >> 40) as f32 / (1u64 << 24) as f32;
        }
        s - 6.0
    };
    // Signal power of a unit sine is 1/2; the sampled noise fills 6000 Hz.
    let sigma = (0.5 * (6000.0 / 2500.0) / 10f32.powf(snr_db / 10.0)).sqrt();
    let n = 60 * 12_000usize;
    let mut bytes = Vec::with_capacity(44 + 2 * n);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + 2 * n as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 1] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    for v in [12_000u32, 24_000] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    for v in [2u16, 16] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(2 * n as u32).to_le_bytes());
    for i in 0..n {
        let s = i
            .checked_sub(12_000)
            .and_then(|k| signal.get(k))
            .copied()
            .unwrap_or(0.0);
        let v = ((s + sigma * gauss()) * 1000.0) as i16;
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
// Tests [@ANCHOR: jt65_waveform]
// Tests [@ANCHOR: jt9_waveform]
// Tests [@ANCHOR: jt4_waveform]
fn wsjtx_decodes_our_jt_audio() {
    let Ok(program) = std::env::var("WSJTX_JT9") else {
        eprintln!("WSJTX_JT9 not set: oracle test skipped");
        return;
    };
    let tmp = crate::testdir_helper::TestDir::new("jtrev");
    for msg in ["CQ K1ABC FN42", "K1ABC W9XYZ -15", "HELLO WORLD"] {
        let cases: [(&str, Vec<f32>); 3] = [
            (
                "-6",
                jt65::waveform(&jt65::encode_message(msg).unwrap(), 1270.5, 1.0, 12_000.0),
            ),
            (
                "-9",
                jt9::waveform(&jt9::encode_message(msg).unwrap(), 1500.0, 6912),
            ),
            (
                "-4",
                jt4::waveform(&jt4::encode_message(msg).unwrap(), 1500.0, 1.0),
            ),
        ];
        for (mode, signal) in cases {
            let wav = tmp.join("000000_0000.wav");
            write_wav(&wav, &signal, -10.0);
            let freq = if mode == "-6" { "1270" } else { "1500" };
            let o = Command::new(&program)
                .args([mode, "-p", "60", "-d", "3", "-f", freq, "-F", "100"])
                .args(["-L", "200", "-S", "200", "-b", "A"])
                .arg(&wav)
                .current_dir(&*tmp)
                .output()
                .expect("run jt9");
            let got = String::from_utf8_lossy(&o.stdout);
            eprintln!("{mode} {msg}: {got}");
            assert!(got.contains(msg), "{mode} {msg}: WSJT-X reported {got:?}");
        }
    }
}
