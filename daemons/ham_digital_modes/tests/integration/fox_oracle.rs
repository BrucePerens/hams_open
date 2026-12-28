// SPDX-License-Identifier: AGPL-3.0-or-later
//! Our Fox waveform against WSJT-X's own foxgen (tools/fox_oracle; test oracle only): same samples, 48 kHz.
//! Set FOX_ORACLE_DIR to the build output directory; without it the test prints a notice and passes.
use ham_digital_modes::ftx::fox;
use std::process::Command;

const CASES: [(&[&str], u32); 4] = [
    (&["K1ABC KH1DX -13"], 300),
    (
        &["K1ABC KH1DX -13", "W9XYZ KH1DX -17", "G4AAA KH1DX -09"],
        300,
    ),
    (&["K1ABC RR73; W9XYZ <KH1DX> -18", "JA1ABC KH1DX +05"], 1500),
    (
        &[
            "K1ABC KH1DX -01",
            "W9XYZ KH1DX -02",
            "G4AAA KH1DX -03",
            "JA1ABC KH1DX -04",
            "VK2ABC KH1DX -05",
        ],
        1000,
    ),
];

#[test]
// Tests [@ANCHOR: ftx_fox_waveform]
// Tests [@ANCHOR: ftx_fox_filter]
fn fox_waveform_matches_wsjtx_foxgen() {
    let Ok(dir) = std::env::var("FOX_ORACLE_DIR") else {
        println!("FOX_ORACLE_DIR not set: oracle test skipped");
        return;
    };
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("fox_oracle.f32");
    for (msgs, nfreq) in CASES {
        let st = Command::new(format!("{dir}/fox_wave"))
            .arg(nfreq.to_string())
            .arg(&out)
            .args(msgs)
            .status()
            .unwrap();
        assert!(st.success());
        let want: Vec<f32> = std::fs::read(&out)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        let got = fox::waveform(msgs, f64::from(nfreq)).unwrap();
        assert_eq!(got.len(), want.len(), "{msgs:?}");
        let worst = got
            .iter()
            .zip(&want)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        println!("{msgs:?} at {nfreq} Hz: worst sample difference {worst}");
        assert!(
            worst < 1e-3,
            "{msgs:?} at {nfreq} Hz: worst difference {worst}"
        );
    }
    let _ = std::fs::remove_file(&out);
}
