// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK144 receiver tests: round trip through our own transmitter, frequency offset, noise,
//! meteor bursts (short, decaying pings) and noise-only rejection.
use ham_digital_modes::msk144::{self, rx};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        let mut s = 0.0f32;
        for _ in 0..12 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s += (self.0 >> 40) as f32 / (1u64 << 24) as f32;
        }
        s - 6.0
    }
}

/// Noise standard deviation per sample for a signal of peak amplitude `amp` at `snr_db` in a
/// 2500 Hz reference bandwidth (the usual WSJT convention; `amp^2 / 2` is the signal power).
fn sigma(amp: f32, snr_db: f32) -> f32 {
    let p = amp * amp / 2.0;
    (p * (6000.0 / 2500.0) / 10f32.powf(snr_db / 10.0)).sqrt()
}

fn audio(msg: &str, centre: f64, frames: usize, lead: usize, trail: usize) -> Vec<f32> {
    let mut a = vec![0f32; lead];
    a.extend(msk144::modulate(
        &msk144::tones(msg).unwrap(),
        centre,
        1.0,
        frames,
    ));
    a.extend(std::iter::repeat_n(0.0, trail));
    a
}

fn add_noise(a: &mut [f32], snr_db: f32, rng: &mut Rng) {
    let sg = sigma(1.0, snr_db);
    for x in a.iter_mut() {
        *x += sg * rng.next();
    }
}

#[test]
// Tests [@ANCHOR: msk144_decode]
// Tests [@ANCHOR: msk144_decoded_struct]
// Tests [@ANCHOR: ham_digital_modes:msk144_pulse]
// Tests [@ANCHOR: ham_digital_modes:msk144_sync_template]
// Tests [@ANCHOR: ham_digital_modes:msk144_baseband]
// Tests [@ANCHOR: ham_digital_modes:msk144_correlate]
// Tests [@ANCHOR: ham_digital_modes:msk144_soft_bits]
// Tests [@ANCHOR: ham_digital_modes:msk144_frame_soft]
// Tests [@ANCHOR: ham_digital_modes:msk144_finish]
fn clean_round_trip_at_any_offset() {
    for (k, msg) in [
        "CQ K1ABC FN42",
        "K1ABC W9XYZ -11",
        "W9XYZ K1ABC R-09",
        "HELLO WORLD",
        "K1ABC W9XYZ RR73",
    ]
    .iter()
    .enumerate()
    {
        let lead = 137 + 211 * k;
        let a = audio(msg, 1500.0, 2, lead, 300);
        let d = rx::decode(&a, 1500.0, 100.0);
        assert!(!d.is_empty(), "{msg}");
        assert_eq!(d[0].text.as_deref(), Some(*msg));
        assert_eq!(d[0].start % 864, lead % 864, "{msg}");
        assert!((d[0].freq_hz - 1500.0).abs() < 3.0, "{}", d[0].freq_hz);
    }
}

#[test]
// Tests [@ANCHOR: msk144_decode]
// Tests [@ANCHOR: ham_digital_modes:msk144_fine_freq]
fn tolerates_frequency_offset_and_phase() {
    for (centre, lead) in [(1440.0, 5), (1560.0, 400), (1511.0, 777), (1475.0, 123)] {
        let a = audio("K1ABC W9XYZ EN37", centre, 2, lead, 100);
        let d = rx::decode(&a, 1500.0, 100.0);
        assert!(!d.is_empty(), "centre {centre}");
        assert_eq!(d[0].text.as_deref(), Some("K1ABC W9XYZ EN37"));
        assert!(
            (d[0].freq_hz as f64 - centre).abs() < 5.0,
            "{} vs {centre}",
            d[0].freq_hz
        );
    }
}

#[test]
// Tests [@ANCHOR: msk144_decode]
fn decodes_in_noise() {
    let mut rng = Rng(99);
    let trials = 20;
    let mut ok = 0;
    for t in 0..trials {
        let mut a = audio("CQ K1ABC FN42", 1500.0, 3, 500 + 31 * t, 700);
        add_noise(&mut a, 4.0, &mut rng);
        ok += rx::decode(&a, 1500.0, 100.0)
            .iter()
            .any(|d| d.text.as_deref() == Some("CQ K1ABC FN42")) as usize;
    }
    assert!(ok >= 18, "{ok} of {trials} at +4 dB");
}

#[test]
// Tests [@ANCHOR: msk144_decode]
// Tests [@ANCHOR: ham_digital_modes:msk144_try_frame]
fn decodes_a_decaying_meteor_burst_between_noise() {
    // A ping: sudden onset, exponential decay of about 60 ms, in a 0.6 s buffer, at a high peak SNR.
    let mut rng = Rng(7);
    let mut a = audio("K1ABC W9XYZ -11", 1500.0, 9, 0, 0);
    a.truncate(7200);
    let onset = 1500usize;
    for (n, x) in a.iter_mut().enumerate() {
        let env = if n < onset {
            0.0
        } else {
            (-((n - onset) as f32) / 720.0).exp()
        };
        *x *= env;
    }
    add_noise(&mut a, 15.0, &mut rng);
    // Peak SNR is 15 dB; the first full frame after the onset holds most of the energy.
    let d = rx::decode(&a, 1500.0, 100.0);
    assert!(
        d.iter()
            .any(|d| d.text.as_deref() == Some("K1ABC W9XYZ -11")),
        "{d:?}"
    );
}

#[test]
// Tests [@ANCHOR: msk144_decode]
fn two_messages_in_one_buffer() {
    let mut a = audio("CQ K1ABC FN42", 1500.0, 1, 100, 900);
    let b = audio("W9XYZ K1ABC -11", 1500.0, 1, 0, 100);
    a.extend(b);
    let d = rx::decode(&a, 1500.0, 100.0);
    let texts: Vec<_> = d.iter().filter_map(|d| d.text.as_deref()).collect();
    assert!(
        texts.contains(&"CQ K1ABC FN42") && texts.contains(&"W9XYZ K1ABC -11"),
        "{texts:?}"
    );
}

#[test]
// Tests [@ANCHOR: msk144_decode]
fn noise_alone_decodes_nothing() {
    let mut rng = Rng(2024);
    for _ in 0..30 {
        let mut a = vec![0f32; 4000];
        add_noise(&mut a, 0.0, &mut rng);
        assert!(rx::decode(&a, 1500.0, 100.0).is_empty());
    }
    assert!(rx::decode(&[0.0; 100], 1500.0, 100.0).is_empty());
}

#[test]
// Tests [@ANCHOR: msk144_decode]
// Tests [@ANCHOR: ham_digital_modes:msk144_decode_block]
fn a_long_strong_signal_does_not_hide_a_later_ping() {
    // A 30 s period: 4 s of one station far above the noise, then a 3-frame ping of another.
    let mut a = audio("CQ K1ABC FN42", 1500.0, 56, 12_000, 0);
    a.resize(20 * 12_000, 0.0);
    a.extend(audio("K1ABC W9XYZ -11", 1500.0, 3, 0, 0));
    let second_at = 20 * 12_000;
    a.resize(30 * 12_000, 0.0);
    // Only the first signal is 10 dB louder.
    for x in a[..second_at].iter_mut() {
        *x *= 3.16;
    }
    add_noise(&mut a, 5.0, &mut Rng(7));
    let d = rx::decode(&a, 1500.0, 100.0);
    assert!(d.iter().any(|d| d.text.as_deref() == Some("CQ K1ABC FN42")));
    let ping = d
        .iter()
        .find(|d| d.text.as_deref() == Some("K1ABC W9XYZ -11"))
        .expect("the later ping");
    assert!(ping.start.abs_diff(second_at) < 3 * 864, "{}", ping.start);
    // A frame that lies in two chunks is reported once.
    let mut starts: Vec<usize> = d.iter().map(|d| d.start).collect();
    starts.sort_unstable();
    assert!(starts.windows(2).all(|w| w[1] - w[0] >= 12), "{starts:?}");
}
