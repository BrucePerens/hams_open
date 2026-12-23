// SPDX-License-Identifier: AGPL-3.0-or-later
//! FST4/FST4W receiver and transmitter against WSJT-X itself, both ways (tools/fst4_oracle; test oracle only):
//! its simulator `fst4sim` writes wav files we decode, and its decoder `fst4_decode_pcm` decodes ours.
//! Set FST4_ORACLE_DIR to the build output directory; without it the tests print a notice and pass.
use super::fst4_rx::noisy;
use ham_digital_modes::fst4::{self, rx::Mode};
use std::path::{Path, PathBuf};
use std::process::Command;

/// (period s, message, FST4W, SNR in 2500 Hz): levels where both decoders succeed reliably.
const CASES: [(u32, &str, bool, f64); 7] = [
    (15, "K1ABC W9XYZ EN34", false, -15.0),
    (30, "CQ DX K1ABC FN42", false, -19.0),
    (60, "W9XYZ K1ABC -15", false, -22.0),
    (120, "K1ABC W9XYZ RR73", false, -24.0),
    (15, "K1ABC FN42 37", true, -13.0),
    (60, "JA1ABC PM95 23", true, -21.0),
    (120, "G4ABC IO91 10", true, -24.0),
];

fn oracle_dir() -> Option<PathBuf> {
    match std::env::var("FST4_ORACLE_DIR") {
        Ok(d) => Some(PathBuf::from(d)),
        Err(_) => {
            println!("FST4_ORACLE_DIR not set: oracle test skipped");
            None
        }
    }
}

fn read_wav(path: &Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    let mut pos = 12;
    while pos + 8 <= b.len() {
        let size = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if &b[pos..pos + 4] == b"data" {
            return b[pos + 8..(pos + 8 + size).min(b.len())]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0)
                .collect();
        }
        pos += 8 + size;
    }
    panic!("no data chunk");
}

fn work_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fst4_oracle_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
// Tests [@ANCHOR: fst4_decode]
fn our_receiver_reads_fst4sim_signals() {
    let Some(dir) = oracle_dir() else { return };
    let work = work_dir("sim");
    for (period, msg, wspr, snr) in CASES {
        let out = Command::new(dir.join("fst4sim"))
            .current_dir(&work)
            .args([
                msg,
                &period.to_string(),
                "1500",
                "0.3",
                "0",
                "0",
                "1",
                &snr.to_string(),
                if wspr { "T" } else { "F" },
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fst4sim failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let name = if period <= 30 {
            "000000_000001.wav"
        } else {
            "000000_0001.wav"
        };
        let audio = read_wav(&work.join(name));
        let mode = if wspr { Mode::Fst4w } else { Mode::Fst4 };
        let d = fst4::rx::decode(&audio, period, mode, 1000.0, 2000.0);
        println!("{period} s {msg:?} at {snr} dB: {d:?}");
        let m = d
            .iter()
            .find(|m| m.text == msg)
            .unwrap_or_else(|| panic!("{period} s {msg} at {snr} dB: {d:?}"));
        assert!((m.freq_hz - 1500.0).abs() < 1.0, "{} vs 1500", m.freq_hz);
        assert!((m.dt_s - 0.3).abs() < 0.1, "dt {}", m.dt_s);
        assert!(
            (m.snr_db as f64 - snr).abs() < 3.0,
            "snr {} vs {snr}",
            m.snr_db
        );
    }
    let _ = std::fs::remove_dir_all(&work);
}

#[test]
// Tests [@ANCHOR: fst4_modulate]
// Tests [@ANCHOR: fst4_transmission]
fn wsjtx_decodes_our_transmissions() {
    let Some(dir) = oracle_dir() else { return };
    let work = work_dir("tx");
    for (period, msg, wspr, snr) in CASES {
        let tones = if wspr {
            fst4::tones_wspr(msg)
        } else {
            fst4::tones(msg)
        }
        .unwrap();
        let tx = fst4::transmission(&tones, period, 1500.0).unwrap();
        // Noise of about 100 counts rms, as the simulator makes, and the signal that many dB above it.
        let sigma_unit = (0.5 * (6000.0 / 2500.0) / 10f64.powf(snr / 10.0)).sqrt();
        let scale = (100.0 / sigma_unit) as f32;
        let raw: Vec<u8> = noisy(&tx, snr, 77)
            .iter()
            .flat_map(|&x| ((x * scale).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes())
            .collect();
        let file = work.join("tx.raw");
        std::fs::write(&file, raw).unwrap();
        let out = Command::new(dir.join("dec/fst4_decode_pcm"))
            .args([
                file.to_str().unwrap(),
                &period.to_string(),
                if wspr { "1" } else { "0" },
                "1000",
                "2000",
                "1500",
                "100",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{period} s {msg:?} at {snr} dB: {text}");
        let line = text
            .lines()
            .find(|l| l.split('|').next().map(str::trim) == Some(msg))
            .unwrap_or_else(|| {
                panic!("WSJT-X did not decode {period} s {msg:?} at {snr} dB: {text}")
            });
        let f: Vec<&str> = line.split('|').collect();
        let freq: f64 = f[1].trim().parse().unwrap();
        assert!((freq - 1500.0).abs() < 1.0, "{line}");
    }
    let _ = std::fs::remove_dir_all(&work);
}
