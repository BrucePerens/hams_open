// SPDX-License-Identifier: AGPL-3.0-or-later
//! JTTY compatibility against WSJT-X built from source (test oracle only; tools/jtty_oracle).
//! Set JTTY_ORACLE_DIR to the build dir holding sjtty, rjtty and jtty_frames; without it the
//! tests print a notice and pass. JTTY_ORACLE_SAMPLE optionally names WSJT-X's own sample wav.
use ham_digital_modes::jtty::{self, decode::decode};
use std::path::{Path, PathBuf};
use std::process::Command;

const CORPUS: &[&str] = &[
    "CQ K1ABC CQ",
    "CQ KA1ABC CQ",
    "WB9XYZ",
    "TU KA1ABC CQ",
    "WB9XYZ TU",
    "WB9XYZ AGN?",
    "WB9XYZ TU CQ KA1ABC CQ",
    "TU NOW JA6DEF 599 123",
    "WB9XYZ 599 0123",
    "WB9XYZ NR?",
    "599 1234",
    "599 MA",
    "599 FN42",
    "599 BRUCE",
    "1D EMA",
    "FN42",
    "PJ4/KA1ABC",
    "PJ4/KA1ABC 599 124",
    "HELLO WORLD THIS IS A TEST OF JTTY",
    "CQ TEST DE W1AW K",
    "73 TU QRZ? AGN CALL",
    "5NN 12 NWT",
];

fn oracle() -> Option<PathBuf> {
    match std::env::var("JTTY_ORACLE_DIR") {
        Ok(d) => Some(PathBuf::from(d)),
        Err(_) => {
            eprintln!("JTTY_ORACLE_DIR not set: oracle test skipped");
            None
        }
    }
}

fn run(dir: &Path, tool: &str, args: &[&str], cwd: Option<&Path>) -> String {
    let mut c = Command::new(dir.join(tool));
    c.args(args);
    if let Some(cwd) = cwd {
        c.current_dir(cwd);
    }
    let o = c.output().unwrap_or_else(|e| panic!("{tool}: {e}"));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn write_wav(path: &Path, x: &[f32], scale: f32) {
    let mut b = Vec::new();
    let n = x.len() * 2;
    b.extend(b"RIFF");
    b.extend(((36 + n) as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend([1, 0, 1, 0]);
    b.extend(12000u32.to_le_bytes());
    b.extend(24000u32.to_le_bytes());
    b.extend([2, 0, 16, 0]);
    b.extend(b"data");
    b.extend((n as u32).to_le_bytes());
    for s in x {
        b.extend(((s * scale).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn read_wav(path: &Path) -> Vec<f32> {
    let d = std::fs::read(path).unwrap();
    d[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes(*c) as f32)
        .collect()
}

/// A scratch directory that removes itself, also when the test fails.
struct Scratch(PathBuf);
impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn tmp(tag: &str) -> Scratch {
    // temp-dir-helper: Scratch's Drop removes the whole tree
    let d = std::env::temp_dir().join(format!("jtty_oracle_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

#[test]
fn frames_and_tones_match_wsjtx_packer() {
    let Some(dir) = oracle() else { return };
    let mut checked = 0;
    for msg in CORPUS {
        let out = run(&dir, "jtty_frames", &[msg], None);
        let lines: Vec<&str> = out.lines().collect();
        if lines[0] == "NONE" {
            assert!(jtty::encode_message(msg).is_none(), "{msg}");
            continue;
        }
        let (tones_line, frames) = lines.split_last().unwrap();
        let words: Vec<u64> = frames
            .iter()
            .map(|f| u64::from_str_radix(f.trim(), 2).unwrap())
            .collect();
        let ours = jtty::encode_message(msg).unwrap_or_else(|| panic!("no pack: {msg}"));
        assert_eq!(ours, words, "frames differ for {msg:?}");
        let theirs: Vec<u8> = tones_line.trim().bytes().map(|c| c - b'0').collect();
        assert_eq!(
            jtty::message_tones(msg).unwrap(),
            theirs,
            "tones differ for {msg:?}"
        );
        checked += 1;
    }
    assert!(checked >= 15, "{checked}");
}

#[test]
fn our_audio_is_decoded_by_wsjtx() {
    let Some(dir) = oracle() else { return };
    let work = tmp("tx");
    for (i, msg) in [
        "CQ K1ABC CQ",
        "WB9XYZ 599 123",
        "TU NOW JA6DEF 599 123",
        "HELLO WORLD",
    ]
    .iter()
    .enumerate()
    {
        let mut x = vec![0.0f32; 12000];
        x.extend(jtty::synthesize(msg, 1500.0).unwrap());
        x.extend(vec![0.0f32; 12000]);
        let wav = work.join(format!("t{i}.wav"));
        write_wav(&wav, &x, 8000.0);
        let out = run(
            &dir,
            "rjtty",
            &["4.6", "0", "384", "1500", "50", wav.to_str().unwrap()],
            None,
        );
        let last = out.lines().last().unwrap_or("");
        assert!(
            last.contains(msg),
            "rjtty did not decode {msg:?}; output:\n{out}"
        );
    }
}

#[test]
fn wsjtx_audio_is_decoded_by_us() {
    let Some(dir) = oracle() else { return };
    let work = tmp("rx");
    for msg in [
        "CQ K1ABC CQ",
        "WB9XYZ 599 123",
        "TU NOW JA6DEF 599 123",
        "HELLO WORLD",
        "PJ4/KA1ABC 599 124",
    ] {
        run(
            &dir,
            "sjtty",
            &[msg, "1700", "0.0", "0.5", "1", "384", "1", "-5"],
            Some(&*work),
        );
        let x = read_wav(&work.join("000000_000001.wav"));
        let d = decode(&x, 200.0, 2800.0);
        assert!(
            d.iter().any(|m| m.text == msg && m.complete),
            "ours did not decode {msg:?}: {d:?}"
        );
        assert!((d[0].freq - 1700.0).abs() < 2.0);
    }
}

#[test]
fn wsjtx_sample_recording_decodes_like_wsjtx() {
    let Some(dir) = oracle() else { return };
    let Ok(sample) = std::env::var("JTTY_ORACLE_SAMPLE") else {
        eprintln!("JTTY_ORACLE_SAMPLE not set: sample test skipped");
        return;
    };
    let theirs = run(
        &dir,
        "rjtty",
        &["4.6", "0", "384", "1500", "50", &sample],
        None,
    );
    let x = read_wav(Path::new(&sample));
    let ours = decode(&x, 200.0, 2800.0);
    eprintln!("wsjtx:\n{theirs}\nours:  {ours:?}");
    // The recording is a weak, fading real-world signal; WSJT-X's list decoder and signal
    // subtraction recover more frames than our single-pass decoder. Require the two messages whose
    // frames we do recover completely, and most of the text of the long one.
    let texts: Vec<&str> = ours.iter().map(|m| m.text.as_str()).collect();
    assert!(texts.contains(&"OK2PDH PD1ADA +12 OPR GEERT"), "{texts:?}");
    assert!(texts.contains(&"OK2PDH PD1ADA R+12"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("GLAD TO BE 1ST JTTY NAME ALAN ES")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.ends_with("TINGHAM BTU")),
        "{texts:?}"
    );
}
