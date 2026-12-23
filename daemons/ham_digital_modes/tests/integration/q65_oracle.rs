// SPDX-License-Identifier: AGPL-3.0-or-later
//! Q65 receiver against WSJT-X itself (tools/q65_oracle; test oracle only): its simulator `q65sim` writes wav files that our receiver
//! decodes. Set Q65_ORACLE_DIR to the build output directory; without it the test prints a notice and passes.
use ham_digital_modes::ftx::message::pack77;
use ham_digital_modes::q65::decode::{decode_audio, SearchParams};
use std::path::{Path, PathBuf};
use std::process::Command;

/// (period s, sub-mode, message, SNR in 2500 Hz): levels where our receiver decodes reliably.
const CASES: [(u32, char, &str, f64); 6] = [
    (15, 'A', "K1ABC W9XYZ EN37", -17.0),
    (30, 'A', "CQ DX K1ABC FN42", -19.0),
    (60, 'A', "W9XYZ K1ABC -15", -21.0),
    (60, 'C', "K1ABC W9XYZ RR73", -20.0),
    (120, 'B', "JA1ABC W9XYZ -12", -22.0),
    (300, 'A', "G4ABC K1ABC IO91", -24.0),
];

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

#[test]
// Tests [@ANCHOR: q65_decode_audio]
fn our_receiver_reads_q65sim_signals() {
    let Ok(dir) = std::env::var("Q65_ORACLE_DIR") else {
        println!("Q65_ORACLE_DIR not set: oracle test skipped");
        return;
    };
    let work: PathBuf =
        std::env::temp_dir().join(format!("q65_oracle_sim_{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    for (period, sub, msg, snr) in CASES {
        let out = Command::new(PathBuf::from(&dir).join("q65sim"))
            .current_dir(&work)
            .args([
                msg,
                &sub.to_string(),
                "1500",
                "0",
                "0.3",
                "0",
                "1",
                &period.to_string(),
                "1",
                "1",
                &snr.to_string(),
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "q65sim failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let name = if period < 30 {
            "000000_000000.wav"
        } else {
            "000000_0000.wav"
        };
        let audio = read_wav(&work.join(name));
        let d = decode_audio(
            &audio,
            &SearchParams {
                period_s: period,
                submode: sub,
                f_min_hz: 1000.0,
                f_max_hz: 2000.0,
                dt_max_s: 1.0,
            },
        );
        println!("{period} s {sub} {msg:?} at {snr} dB: {d:?}");
        let bits = pack77(msg).unwrap();
        let m = d
            .iter()
            .find(|m| m.bits77 == bits)
            .unwrap_or_else(|| panic!("{period} s {sub} {msg} at {snr} dB: {d:?}"));
        assert!((m.f0_hz - 1500.0).abs() < 2.0, "{} vs 1500", m.f0_hz);
        assert!((m.dt_s - 0.3).abs() < 0.15, "dt {}", m.dt_s);
    }
    let _ = std::fs::remove_dir_all(&work);
}
