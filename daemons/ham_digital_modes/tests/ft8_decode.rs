// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8 receive tests: our own audio with several signals, noise and offsets, plus a diff against
//! the ft8_lib test oracle (tools/ft8_lib_oracle) on WSJT-X ft8sim slots when FT8_LIB_ORACLE_DIR
//! and ft8sim are available.
use ham_digital_modes::ft8::{encode_message, synthesize_waveform, Ft8Decoder};
use std::process::Command;

/// A scratch directory that removes itself, also when the test fails.
struct Scratch(std::path::PathBuf);
impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}
impl AsRef<std::path::Path> for Scratch {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}
impl Scratch {
    // temp-dir-helper: Drop removes the whole tree
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

fn noise(n: usize, seed: &mut u64) -> Vec<f32> {
    (0..n)
        .map(|_| {
            let mut s = 0.0;
            for _ in 0..12 {
                *seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                s += (*seed >> 40) as f64 / (1u64 << 24) as f64;
            }
            (s - 6.0) as f32
        })
        .collect()
}

/// A 15 s slot holding `sigs` = (message, tone-0 Hz, start s, SNR dB in 2500 Hz) plus noise.
fn slot(sigs: &[(&str, f32, f32, f64)], seed: u64) -> Vec<f32> {
    let mut x = vec![0.0f32; 15 * 12000];
    for &(m, f0, t0, snr) in sigs {
        let w = synthesize_waveform(&encode_message(m).unwrap(), 12000, f0).unwrap();
        let amp = (2.0 * 2500.0 / 6000.0f64).sqrt() * 10f64.powf(snr / 20.0);
        let s = (t0 * 12000.0) as usize;
        for (i, v) in w.iter().enumerate() {
            x[s + i] += (*v as f64 * amp) as f32;
        }
    }
    let mut sd = seed;
    for (a, b) in x.iter_mut().zip(noise(15 * 12000, &mut sd)) {
        *a += b;
    }
    x
}

fn decode(x: &[f32]) -> Vec<(String, i32, f32, f32)> {
    let mut d = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
    d.feed(x);
    d.decode_timed()
}

#[test]
// Tests [@ANCHOR: ftx_ft8_decode]
// Tests [@ANCHOR: ftx_ft8_decode_with]
// Tests [@ANCHOR: ftx_rx_decode]
// Tests [@ANCHOR: ftx_rx_tone_amp]
// Tests [@ANCHOR: ftx_rx_spectrogram]
// Tests [@ANCHOR: ftx_rx_grid_sync]
// Tests [@ANCHOR: ftx_rx_amp_sync]
// Tests [@ANCHOR: ftx_rx_llr]
// Tests [@ANCHOR: ftx_df]
// Tests [@ANCHOR: ftx_hop]
// Tests [@ANCHOR: ftx_bin]
// Tests [@ANCHOR: ftx_bits]
// Tests [@ANCHOR: ftx_is_sync]
fn several_signals_in_one_slot() {
    let sigs = [
        ("CQ K1ABC FN42", 600.0f32, 0.5f32, -8.0),
        ("W9XYZ K1ABC -12", 1203.0, 0.7, -10.0),
        ("K6BP W1AW R-09", 1850.0, 0.4, -12.0),
        ("CQ DX JA1ZZZ PM95", 2400.0, 1.1, -15.0),
    ];
    let d = decode(&slot(&sigs, 5));
    for (m, f0, t0, _) in sigs {
        let g = d
            .iter()
            .find(|g| g.0 == m)
            .unwrap_or_else(|| panic!("{m} missing from {d:?}"));
        assert!((g.2 - f0).abs() < 2.0, "{m}: freq {}", g.2);
        assert!((g.3 - t0).abs() < 0.05, "{m}: start {}", g.3);
    }
    assert_eq!(d.len(), 4, "{d:?}");
}

#[test]
fn snr_estimate_tracks_the_injected_snr() {
    let d = decode(&slot(&[("CQ K1ABC FN42", 1000.0, 0.5, -12.0)], 9));
    let snr = d[0].1;
    assert!((snr + 12).abs() <= 3, "estimated {snr} dB for -12");
}

#[test]
fn noise_only_decodes_nothing() {
    assert!(decode(&slot(&[], 3)).is_empty());
}

#[test]
fn garbage_audio_does_not_panic() {
    assert!(decode(&vec![f32::NAN; 15 * 12000]).is_empty());
    assert!(decode(&vec![f32::INFINITY; 15 * 12000]).is_empty());
    assert!(decode(&[]).is_empty());
    assert!(decode(&[0.0; 500]).is_empty());
}

/// Every message the ft8_lib oracle decodes from WSJT-X ft8sim slots, we decode too.
#[test]
fn decodes_at_least_what_the_ft8_lib_oracle_does() {
    let (Ok(dir), true) = (
        std::env::var("FT8_LIB_ORACLE_DIR"),
        Command::new("ft8sim").output().is_ok(),
    ) else {
        eprintln!("FT8_LIB_ORACLE_DIR or ft8sim missing: oracle diff skipped");
        return;
    };
    let tmp = Scratch::new("ft8or");
    let (mut ours_n, mut theirs_n, mut missed) = (0, 0, vec![]);
    for (msg, snr) in [
        ("CQ K1ABC FN42", "-8"),
        ("K1ABC W9XYZ EN37", "-14"),
        ("K1ABC W9XYZ -12", "-16"),
        ("CQ DX K6BP CM87", "-18"),
        ("W9XYZ K1ABC RR73", "-19"),
        ("K1ABC W9XYZ R-09", "-20"),
        // every other message type
        ("K1ABC RR73; W9XYZ <KH1/KH7Z> -08", "-10"),
        ("WA9XYZ KA1ABC R 16A EMA", "-10"),
        ("K1ABC W9XYZ 1D NB", "-10"),
        ("0123456789ABCDEF01", "-10"),
        ("TU; W9XYZ K1ABC R 579 MA", "-10"),
        ("K1ABC G8ABC 559 0013", "-10"),
        ("K1ABC PJ4/G8ABC 579 CA", "-10"),
        ("<WA9XYZ> PJ4/KA1ABC RR73", "-10"),
        ("CQ PJ4/KA1ABC", "-10"),
        ("PJ4/KA1ABC <W9XYZ> 73", "-10"),
        ("<PA3XYZ> <G4ABC/P> R 590003 IO91NP", "-10"),
        ("<K1ABC> W9XYZ -12", "-10"),
        ("W1AW/P K1ABC 17B SB", "-10"),
    ] {
        let st = Command::new("ft8sim")
            .current_dir(&tmp)
            .args([msg, "1500.0", "0.0", "0.0", "0.0", "1", snr])
            .output()
            .unwrap();
        assert!(st.status.success());
        let wav = std::fs::read_dir(&tmp)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "wav"))
            .unwrap();
        let b = std::fs::read(&wav).unwrap();
        let x: Vec<f32> = b[44..]
            .chunks(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect();
        let out = Command::new(format!("{dir}/ft8_oracle_decode"))
            .arg(&wav)
            .output()
            .unwrap();
        let theirs: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.split('|').next().unwrap().trim().to_string())
            .collect();
        let ours: Vec<String> = decode(&x).into_iter().map(|d| d.0).collect();
        eprintln!("{snr:>4} dB {msg}: ft8_lib {theirs:?}  ours {ours:?}");
        std::fs::remove_file(&wav).unwrap();
        ours_n += ours.len();
        theirs_n += theirs.len();
        missed.extend(theirs.into_iter().filter(|t| !ours.contains(t)));
    }
    eprintln!("decoded: ours {ours_n}, ft8_lib {theirs_n}");
    assert!(
        missed.is_empty(),
        "ft8_lib decoded what we did not: {missed:?}"
    );
}

/// Every message type survives TX audio -> noise -> our decoder, and a hashed call resolves once the
/// call has been heard in an earlier slot.
#[test]
#[ignore = "slow (over a minute in a debug build); run with --ignored; hashes_resolve_across_slots below keeps the hash path in the gate"]
fn all_message_types_decode_and_hashes_resolve_across_slots() {
    let mut d = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
    let mut run = |m: &str, seed: u64| -> Vec<String> {
        d.reset();
        d.feed(&slot(&[(m, 1500.0, 0.5, -8.0)], seed));
        d.decode().into_iter().map(|x| x.0).collect()
    };
    for (i, m) in [
        "K1ABC RR73; W9XYZ <KH1/KH7Z> -08",
        "WA9XYZ KA1ABC R 16A EMA",
        "K1ABC W9XYZ 32F DX",
        "0123456789ABCDEF01",
        "TU; W9XYZ K1ABC R 579 MA",
        "K1ABC G8ABC 559 0013",
        "<PA3XYZ> <G4ABC/P> R 590003 IO91NP",
    ]
    .iter()
    .enumerate()
    {
        let want =
            ham_digital_modes::ftx::message::unpack77(&ham_digital_modes::ftx::pack77(m).unwrap())
                .unwrap();
        assert_eq!(run(m, 40 + i as u64), vec![want], "{m}");
    }
    hash_chain(&mut run);
}

/// Unknown hash, then the call is heard, then the hash resolves.
fn hash_chain(run: &mut impl FnMut(&str, u64) -> Vec<String>) {
    assert_eq!(
        run("PJ4/KA1ABC <W9XYZ> 73", 61),
        vec!["PJ4/KA1ABC <...> 73"]
    );
    assert_eq!(run("CQ W9XYZ EN37", 62), vec!["CQ W9XYZ EN37"]);
    assert_eq!(
        run("PJ4/KA1ABC <W9XYZ> 73", 63),
        vec!["PJ4/KA1ABC <W9XYZ> 73"]
    );
}

#[test]
fn hashes_resolve_across_slots() {
    let mut d = Ft8Decoder::new(12000, 200.0, 3000.0).unwrap();
    let mut run = |m: &str, seed: u64| -> Vec<String> {
        d.reset();
        d.feed(&slot(&[(m, 1500.0, 0.5, -8.0)], seed));
        d.decode().into_iter().map(|x| x.0).collect()
    };
    hash_chain(&mut run);
}

/// A lone signal at -20 dB is beyond belief propagation (it decodes about a quarter of them);
/// the ordered-statistics fallback decodes about half, and noise alone still gives nothing.
#[test]
// Tests [@ANCHOR: ftx_osd_decode]
// Tests [@ANCHOR: ftx_rx_mode_struct]
fn lone_signals_at_minus_20_db_decode_beyond_belief_propagation() {
    let m = "CQ K1ABC FN42";
    let mut ok = 0;
    for t in 0..30u64 {
        let f0 = 800.0 + t as f32 * 13.7;
        let mut sd = t * 7919 + 3;
        let w = synthesize_waveform(&encode_message(m).unwrap(), 12000, f0).unwrap();
        let mut x = noise(15 * 12000, &mut sd);
        let amp = (2.0 * 2500.0 / 6000.0f64).sqrt() * 10f64.powf(-20.0 / 20.0);
        let s0 = 6000 + (t as usize * 37) % 3000;
        for (i, v) in w.iter().enumerate() {
            x[s0 + i] += (*v as f64 * amp) as f32;
        }
        let d = ham_digital_modes::ftx::ft8_rx::decode(&x, f0 as f64 - 8.0, f0 as f64 + 8.0);
        ok += d.iter().any(|g| g.text == m) as u32;
        assert!(d.iter().all(|g| g.text == m), "false decode {d:?}");
    }
    assert!(ok >= 11, "{ok}/30");
}
