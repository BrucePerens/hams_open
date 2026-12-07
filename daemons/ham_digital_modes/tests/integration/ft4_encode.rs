// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT4 transmit tests: tones against WSJT-X golden values (tests/ftx_data/oracle_golden.txt, field
//! 5) and waveform sanity; JTTY-style live oracle waveform comparison needs FT4_ORACLE_DIR.
use ham_digital_modes::ftx::ft4;
use std::process::Command;

fn golden() -> Vec<(String, Vec<u8>)> {
    include_str!("../ftx_data/oracle_golden.txt")
        .lines()
        .filter(|l| !l.contains("*** bad message ***"))
        // WSJT-X's FT4 generator refuses some message types (all-zero tones); FT4 carries the rest.
        .filter(|l| {
            l.split('|')
                .nth(4)
                .is_some_and(|t| t.bytes().any(|c| c != b'0'))
        })
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            (f[0].to_string(), f[4].bytes().map(|c| c - b'0').collect())
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: ftx_ft4_tones]
// Tests [@ANCHOR: ftx_ft4_tones_from_bits]
// Tests [@ANCHOR: ftx_ft4_scramble]
fn tones_match_wsjtx() {
    let g = golden();
    assert!(g.len() >= 20);
    for (m, t) in g {
        assert_eq!(ft4::tones(&m).unwrap().to_vec(), t, "{m}");
    }
}

#[test]
fn scramble_is_its_own_inverse() {
    let b = [1u8; 77];
    assert_eq!(ft4::scramble(&ft4::scramble(&b)), b);
    assert_ne!(ft4::scramble(&b), b);
}

#[test]
// Tests [@ANCHOR: ftx_ft4_synthesize]
// Tests [@ANCHOR: ftx_ft4_modulate]
// Tests [@ANCHOR: ftx_ft4_pulse]
fn audio_has_the_ft4_length_and_tone_frequencies() {
    let w = ft4::synthesize("CQ K1ABC FN42", 1500.0).unwrap();
    assert_eq!(w.len(), 105 * 576);
    assert!(w.iter().all(|s| s.abs() <= 1.0));
    assert!(w[0].abs() < 1e-3 && w[w.len() - 1].abs() < 1e-2);
    for (tone, hz) in [(0u8, 1500.0f64), (3u8, 1500.0 + 3.0 * 12000.0 / 576.0)] {
        let w = ft4::modulate(&[tone; 103], 1500.0);
        let mid = &w[20 * 576..80 * 576];
        let crossings = mid.windows(2).filter(|p| p[0] < 0.0 && p[1] >= 0.0).count() as f64;
        let measured = crossings / (mid.len() as f64 / 12000.0);
        assert!((measured - hz).abs() < 1.0, "tone {tone}: {measured} Hz");
    }
}

#[test]
fn audio_matches_the_wsjtx_waveform() {
    let Ok(dir) = std::env::var("FT4_ORACLE_DIR") else {
        eprintln!("FT4_ORACLE_DIR not set: oracle waveform test skipped");
        return;
    };
    for m in ["CQ K1ABC FN42", "K1ABC W9XYZ -12"] {
        let out = Command::new(format!("{dir}/ft4_wave"))
            .args([m, "1500"])
            .output()
            .unwrap();
        let theirs: Vec<f32> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().parse().unwrap())
            .collect();
        let ours = ft4::synthesize(m, 1500.0).unwrap();
        assert_eq!(theirs.len(), ours.len());
        let worst = ours
            .iter()
            .zip(&theirs)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 0.02, "{m}: worst sample difference {worst}");
    }
}
