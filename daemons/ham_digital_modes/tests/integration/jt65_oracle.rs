// SPDX-License-Identifier: AGPL-3.0-or-later
//! JT65 decoder against WSJT-X's own signal simulator (tools/jt65_oracle builds `jt65sim`; test oracle only).
//! Set JT65_ORACLE_DIR to the build output directory; without it the test prints a notice and passes.
use ham_digital_modes::jt65::decode_audio;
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
// Tests [@ANCHOR: jt65_decode_audio]
fn our_decoder_reads_jt65sim_signals() {
    let Ok(dir) = std::env::var("JT65_ORACLE_DIR") else {
        println!("JT65_ORACLE_DIR not set: oracle test skipped");
        return;
    };
    let sim = PathBuf::from(&dir).join("jt65sim");
    let work = std::env::temp_dir().join(format!("jt65_oracle_{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    for (msg, snr, f0) in [
        ("K1ABC W9XYZ EN34", -15, 1500),
        ("CQ W1AW FN31", -20, 1200),
        ("HELLO WORLD", -18, 1800),
        ("K1ABC W9XYZ RRR", -21, 900),
        ("K1ABC W9XYZ R-12", -10, 2100),
    ] {
        let st = Command::new(&sim)
            .current_dir(&work)
            .args([
                "-n",
                "1",
                "-f",
                "1",
                "-s",
                &format!("\\{snr}"),
                "-F",
                &f0.to_string(),
                "-p",
                "-M",
                msg,
            ])
            .output()
            .unwrap();
        assert!(
            st.status.success(),
            "jt65sim failed: {}",
            String::from_utf8_lossy(&st.stderr)
        );
        let audio = read_wav(&work.join("000000_0001.wav"));
        let d = decode_audio(
            &audio,
            12000.0,
            1.0,
            f0 as f64 - 150.0,
            f0 as f64 + 150.0,
            3.0,
        );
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
        assert!((d[0].frequency_hz - f0 as f64).abs() < 1.0);
        assert!((d[0].start_s - 1.0).abs() < 0.1, "start {}", d[0].start_s);
    }
    let _ = std::fs::remove_dir_all(&work);
}
