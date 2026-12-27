// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 against WSJT-X's own simulator and decoder (test oracle only; tools/msk144_oracle). Set
//! MSK144_ORACLE_DIR to the build dir holding msk144sim and msk144_decode_pcm; without it the test prints a notice and passes.
use ham_digital_modes::msk144::{self, rx, short};
use std::path::PathBuf;
use std::process::Command;

const CORPUS: &[&str] = &[
    "K1ABC W9XYZ EN37",
    "CQ KH1/KH7Z",
    "W9XYZ K1ABC -11",
    "K1ABC W9XYZ RR73",
];

/// 16-bit mono samples of a WSJT-X wav file (44-byte header), as floats.
fn read_wav(path: &std::path::Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    b[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32)
        .collect()
}

#[test]
// Tests [@ANCHOR: msk144_decode]
fn decodes_wsjtx_simulated_pings() {
    let Ok(dir) = std::env::var("MSK144_ORACLE_DIR") else {
        eprintln!("MSK144_ORACLE_DIR not set: oracle test skipped");
        return;
    };
    let sim = PathBuf::from(dir).join("msk144sim");
    let mut total = 0;
    let mut ok = 0;
    for msg in CORPUS {
        let tmp = crate::testdir_helper::TestDir::new("msk144sim");
        // 15 s period, 1500 Hz, ping width 0.12 s, peak SNR 6 dB (2500 Hz), 4 files.
        let o = Command::new(&sim)
            .args([msg, "15", "1500", "0.12", "6", "4"])
            .current_dir(&*tmp)
            .output()
            .expect("run msk144sim");
        assert!(o.status.success());
        for i in 1..=4 {
            let a = read_wav(&tmp.join(format!("000000_{i:06}.wav")));
            total += 1;
            ok += rx::decode(&a, 1500.0, 100.0)
                .iter()
                .any(|d| d.text.as_deref() == Some(*msg)) as usize;
        }
    }
    eprintln!("{ok} of {total} simulated pings decoded");
    assert!(
        ok * 4 >= total * 3,
        "{ok} of {total} simulated pings decoded"
    );
}

/// A burst of our own audio in noise, as raw signed 16-bit 12 kHz samples: 2 s of noise around the
/// burst, `snr_db` in 2500 Hz. The noise generator is seeded, so the file is the same every run.
fn noisy_pcm(burst: &[f32], snr_db: f32, seed: u64) -> Vec<u8> {
    let mut state = seed;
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
    let mut a = vec![0f32; 24_000];
    a.extend_from_slice(burst);
    a.extend(std::iter::repeat_n(0.0, 24_000));
    a.iter()
        .flat_map(|&x| (((x + sigma * gauss()) * 1000.0) as i16).to_le_bytes())
        .collect()
}

#[test]
// Tests [@ANCHOR: msk144_tones]
// Tests [@ANCHOR: msk40_tones]
// Tests [@ANCHOR: msk40_modulate]
fn wsjtx_decodes_our_audio() {
    let Ok(dir) = std::env::var("MSK144_ORACLE_DIR") else {
        eprintln!("MSK144_ORACLE_DIR not set: oracle test skipped");
        return;
    };
    let decoder = PathBuf::from(dir).join("msk144_decode_pcm");
    let tmp = crate::testdir_helper::TestDir::new("msk144dec");
    let reports = |burst: &[f32], seed: u64, calls: &[&str]| {
        let f = tmp.join("ours.raw");
        std::fs::write(&f, noisy_pcm(burst, 8.0, seed)).unwrap();
        let o = Command::new(&decoder)
            .arg(&f)
            .args(calls)
            .current_dir(&*tmp)
            .output()
            .expect("run msk144_decode_pcm");
        assert!(
            o.status.success(),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    for (k, msg) in CORPUS.iter().enumerate() {
        let burst = msk144::modulate(&msk144::tones(msg).unwrap(), 1500.0, 1.0, 8);
        let got = reports(&burst, k as u64 + 1, &[]);
        assert!(got.contains(msg), "{msg}: WSJT-X reported {got:?}");
    }
    // WSJT-X reports only report numbers 7..15 (R-03 to 73) of a short frame.
    for (k, report) in ["R+06", "RRR", "73"].iter().enumerate() {
        let msg = format!("<K1ABC W9XYZ> {report}");
        let burst = short::modulate(&short::tones(&msg).unwrap(), 1500.0, 1.0, 20);
        let got = reports(&burst, k as u64 + 11, &["K1ABC", "W9XYZ"]);
        assert!(got.contains(&msg), "{msg}: WSJT-X reported {got:?}");
    }
}
