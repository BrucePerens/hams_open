// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 receiver against WSJT-X's own simulator (test oracle only; tools/msk144_oracle). Set
//! MSK144_ORACLE_DIR to the build dir holding msk144sim; without it the test prints a notice and passes.
use ham_digital_modes::msk144::rx;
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
