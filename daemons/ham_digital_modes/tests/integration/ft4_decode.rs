// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT4 receive tests: our own audio, with noise and offsets.
use ham_digital_modes::ftx::{ft4, ft4_rx};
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
    // Sum of 12 uniforms: close enough to Gaussian, unit variance.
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

/// A slot of 72576 samples with the signal placed at `dt` s and `snr` dB in 2500 Hz.
fn slot(text: &str, f0: f64, dt: f64, snr: f64, seed: u64) -> Vec<f32> {
    let w = ft4::synthesize(text, f0).unwrap();
    let mut x = vec![0.0f32; 72576];
    let start = ((dt + 0.5) * 12000.0) as usize - ft4::NSPS;
    let amp = (2.0 * 2500.0 / 6000.0f64).sqrt() * 10f64.powf(snr / 20.0);
    let mut s = seed;
    let n = noise(x.len(), &mut s);
    for (i, v) in w.iter().enumerate() {
        if start + i < x.len() {
            x[start + i] = (*v as f64 * amp) as f32;
        }
    }
    for (a, b) in x.iter_mut().zip(n) {
        *a += b;
    }
    x
}

#[test]
// Tests [@ANCHOR: ftx_ft4_decode]
// Tests [@ANCHOR: ftx_ft4_decode_with]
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
fn decodes_clean_and_offset() {
    for (msg, f0, dt) in [
        ("CQ W9XYZ EN37", 1500.0, 0.0),
        ("K1ABC W9XYZ -12", 937.3, 0.13),
        ("W9XYZ K1ABC R-09", 2411.0, -0.2),
    ] {
        let x = slot(msg, f0, dt, 0.0, 7);
        let d = ft4_rx::decode(&x, 300.0, 2900.0);
        assert!(d.iter().any(|d| d.text == msg), "{msg}: {d:?}");
        let g = d.iter().find(|d| d.text == msg).unwrap();
        assert!(
            (g.freq - f0).abs() < 3.0 && (g.dt - dt).abs() < 0.01,
            "{g:?}"
        );
    }
}

#[test]
fn noise_only_decodes_nothing() {
    let mut s = 3;
    assert!(ft4_rx::decode(&noise(72576, &mut s), 300.0, 2900.0).is_empty());
}

#[test]
fn weak_signal_sweep() {
    let mut ok = 0;
    let mut tot = 0;
    for snr in [-10.0, -12.0, -14.0] {
        for seed in 0..4 {
            let x = slot(
                "CQ W9XYZ EN37",
                1200.0 + 37.0 * seed as f64,
                0.05,
                snr,
                100 + seed,
            );
            tot += 1;
            if ft4_rx::decode(&x, 300.0, 2900.0)
                .iter()
                .any(|d| d.text == "CQ W9XYZ EN37")
            {
                ok += 1;
            }
        }
        eprintln!("snr {snr}: cumulative {ok}/{tot}");
    }
    assert!(ok >= 4, "{ok}/{tot}");
}

fn read_wav16(path: &std::path::Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    b[44..]
        .chunks(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32)
        .collect()
}

/// WSJT-X's own FT4 simulator (tools/ftx_oracle builds `ft4sim`) writes noisy slots, optionally
/// with Watterson fading; we must decode them. Needs FT4_ORACLE_DIR.
#[test]
fn decodes_wsjtx_ft4sim_audio() {
    let Ok(dir) = std::env::var("FT4_ORACLE_DIR") else {
        eprintln!("FT4_ORACLE_DIR not set: ft4sim test skipped");
        return;
    };
    let tmp = Scratch::new("ft4sim");
    let mut report = String::new();
    for (msg, f0, dt, fspread, delay, snr, need) in [
        ("CQ W9XYZ EN37", "1500", "0.0", "0", "0", "-8", true),
        ("K1ABC W9XYZ R-09", "800", "0.2", "0", "0", "-12", true),
        ("CQ DX K1ABC FN42", "2200", "-0.1", "0", "0", "-14", false),
        ("CQ W9XYZ EN37", "1500", "0.0", "1.0", "0.5", "-4", false),
    ] {
        let st = Command::new(format!("{dir}/ft4sim"))
            .current_dir(&tmp)
            .args([msg, f0, dt, fspread, delay, "1", snr])
            .output()
            .unwrap();
        assert!(st.status.success());
        let wav = std::fs::read_dir(&tmp)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "wav"))
            .unwrap();
        let x = read_wav16(&wav);
        std::fs::remove_file(&wav).unwrap();
        let got = ft4_rx::decode(&x, 300.0, 2900.0)
            .iter()
            .any(|d| d.text == msg);
        report += &format!("{msg} f0 {f0} dt {dt} fspread {fspread} snr {snr}: {got}\n");
        assert!(got || !need, "{report}");
    }
    eprintln!("{report}");
}

#[test]
fn garbage_audio_does_not_panic() {
    let mut x = vec![f32::NAN; 72576];
    assert!(ft4_rx::decode(&x, 300.0, 2900.0).is_empty());
    x.fill(f32::INFINITY);
    assert!(ft4_rx::decode(&x, 300.0, 2900.0).is_empty());
    assert!(ft4_rx::decode(&[], 300.0, 2900.0).is_empty());
    assert!(ft4_rx::decode(&[0.0; 100], 300.0, 2900.0).is_empty());
}

// Tests [@ANCHOR: ftx_ft4_decode]
#[test]
fn a_reversed_or_non_finite_frequency_range_finds_nothing() {
    let x = vec![0.1f32; 12_000 * 8];
    for (lo, hi) in [
        (2900.0, 300.0),
        (300.0, f64::NAN),
        (f64::NAN, 2900.0),
        (f64::INFINITY, f64::INFINITY),
        (300.0, f64::INFINITY),
        (1000.0, 1001.0),
    ] {
        assert!(ft4_rx::decode(&x, lo, hi).is_empty(), "{lo} {hi}");
    }
}

// Tests [@ANCHOR: ftx_ft4_decode]
#[test]
fn a_range_far_past_nyquist_is_clamped_not_allocated() {
    // 1e9 Hz used to size a spectrogram of hundreds of millions of bins (out-of-memory abort).
    let x = vec![0.1f32; 12_000 * 8];
    assert!(ft4_rx::decode(&x, 300.0, 1e9).is_empty());
    assert!(ft4_rx::decode(&x, 1e8, 1e9).is_empty());
}

// Tests [@ANCHOR: ftx_ft4_decode]
#[test]
fn a_range_far_below_zero_is_clamped_not_allocated() {
    // A -1e9 Hz low edge sized a spectrogram of hundreds of millions of bins just like a 1e9 high edge.
    let x = vec![0.1f32; 12_000 * 8];
    assert!(ft4_rx::decode(&x, -1e9, 3000.0).is_empty());
    assert!(ft4_rx::decode(&x, f64::MIN, 3000.0).is_empty());
}

/// A lone signal at -15 dB is at the edge of belief propagation (about 4 in 10 decode); the
/// ordered-statistics fallback decodes about 6 in 10, and noise alone still gives nothing.
#[test]
// Tests [@ANCHOR: ftx_osd_decode]
// Tests [@ANCHOR: ftx_rx_mode_struct]
fn lone_signals_at_minus_15_db_decode_beyond_belief_propagation() {
    let m = "CQ K1ABC FN42";
    let mut ok = 0;
    for t in 0..30u64 {
        let f0 = 800.0 + t as f64 * 13.7;
        let mut sd = t * 7919 + 3;
        let w = ft4::synthesize(m, f0).unwrap();
        let mut x = noise(90000, &mut sd);
        let amp = (2.0 * 2500.0 / 6000.0f64).sqrt() * 10f64.powf(-15.0 / 20.0);
        let s0 = 6000 + (t as usize * 37) % 3000;
        for (i, v) in w.iter().enumerate() {
            x[s0 + i] += (*v as f64 * amp) as f32;
        }
        let d = ft4_rx::decode(&x, f0 - 8.0, f0 + 8.0);
        ok += d.iter().any(|g| g.text == m) as u32;
        assert!(d.iter().all(|g| g.text == m), "false decode {d:?}");
    }
    assert!(ok >= 16, "{ok}/30");
    for t in 0..4u64 {
        let mut sd = t + 99;
        assert!(ft4_rx::decode(&noise(90000, &mut sd), 300.0, 3000.0).is_empty());
    }
}

/// A strong signal that is not FT4 (an FT8 transmission filling the slot) decodes as nothing. The ordered-statistics
/// fallback used to turn it into a message with a passing CRC, with 43 of the 174 bits against it.
// Tests [@ANCHOR: ftx_rx_hard_errors]
// Tests [@ANCHOR: ftx_rx_decode_pass]
#[test]
fn an_ft8_signal_in_the_slot_decodes_as_no_ft4_message() {
    const RATE: usize = 48_000;
    let tones = ham_digital_modes::ft8::encode_message("CQ K1ABC FN42").unwrap();
    let ft8 = ham_digital_modes::ft8::synthesize_waveform(&tones, RATE as u32, 1500.0).unwrap();
    let mut audio = vec![0.0f32; RATE / 2];
    audio.extend(ft8.iter().map(|s| s * 0.3));
    audio.resize(15 * RATE, 0.0);
    // White Gaussian noise 30 dB below the signal in 2500 Hz, from a fixed seed.
    let sigma = (0.3f64 * 0.3 / 2.0 / 1000.0 * (RATE as f64 / 2.0) / 2500.0).sqrt();
    let mut seed = 12_345u64;
    let mut uniform = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for s in audio.iter_mut() {
        let radius = (-2.0 * (1.0 - uniform()).ln()).sqrt();
        *s += (sigma * radius * (std::f64::consts::TAU * uniform()).cos()) as f32;
    }
    // As 16-bit sound-card samples.
    let audio: Vec<f32> = audio
        .iter()
        .map(|&s| f32::from((s * 32767.0) as i16) / 32768.0)
        .collect();
    // The second 7.5 s FT4 slot, which holds the FT8 transmission's second half.
    let mut decoder =
        ham_digital_modes::ft8::Ft8Decoder::new_ft4(RATE as u32, 200.0, 3000.0).unwrap();
    // The window starts 20 ms late, as a slot cut on chunk boundaries can.
    decoder.feed(&audio[15 * RATE / 2 + RATE / 50..]);
    decoder.feed(&vec![0.0; RATE / 50]);
    let got = decoder.decode_timed();
    assert!(got.is_empty(), "false decode {got:?}");
}
