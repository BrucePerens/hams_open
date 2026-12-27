// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT4 receiver against WSJT-X's own signal simulator (tools/jt4_oracle builds `jt4sim`; test oracle only).
//! Set JT4_ORACLE_DIR to the build output directory; without it the test prints a notice and passes.
use ham_digital_modes::jt4_rx::decode_audio;
use std::path::PathBuf;
use std::process::Command;

fn read_wav(path: &std::path::Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    let mut pos = 12;
    while pos + 8 <= b.len() {
        let size = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if &b[pos..pos + 4] == b"data" {
            return b[pos + 8..(pos + 8 + size).min(b.len())]
                .chunks_exact(2)
                .map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0)
                .collect();
        }
        pos += 8 + size;
    }
    panic!("no data chunk");
}

#[test]
// Tests [@ANCHOR: jt4_decode_audio]
fn our_decoder_reads_jt4sim_signals() {
    let Ok(dir) = std::env::var("JT4_ORACLE_DIR") else {
        println!("JT4_ORACLE_DIR not set: oracle test skipped");
        return;
    };
    let sim = PathBuf::from(&dir).join("jt4sim");
    let work = std::env::temp_dir().join(format!("jt4_oracle_{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    for (msg, snr) in [
        ("K1ABC W9XYZ EN34", -10),
        ("CQ W1AW FN31", -15),
        ("HELLO WORLD", -18),
        ("K1ABC W9XYZ RRR", -20),
        ("K1ABC W9XYZ R-12", -8),
    ] {
        let out = Command::new(&sim)
            .current_dir(&work)
            .args([msg, "A", "1", "0", "0.0", "1", &snr.to_string()])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "jt4sim failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let audio = read_wav(&work.join("000000_0001.wav"));
        let d = decode_audio(&audio, 12000.0, 1.0, 850.0, 1150.0, 4.0);
        println!(
            "{msg:?} at {snr} dB: {:?}",
            d.iter()
                .map(|x| (&x.text, x.frequency_hz, x.start_s))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            d.first().map(|x| x.text.as_str()),
            Some(msg),
            "{msg} at {snr} dB"
        );
        assert!((d[0].frequency_hz - 1000.0).abs() < 1.5);
    }
    let _ = std::fs::remove_dir_all(&work);
}
