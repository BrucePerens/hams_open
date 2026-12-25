// SPDX-License-Identifier: AGPL-3.0-or-later
//! MSK40 (MSK144 short message) tests: message hash, codeword and tones against golden values from
//! WSJT-X (the oracle, tools/msk144_oracle/msk40_frames), belief propagation, and the receiver in
//! noise and as a short meteor-style burst.
use ham_digital_modes::msk144::msk40::{self, REPORTS};

struct Golden {
    msg: String,
    bits: [u8; 16],
    cw: Vec<u8>,
    tones: Vec<u8>,
    hash: u16,
}

fn golden() -> Vec<Golden> {
    include_str!("../msk144_data/oracle_golden40.txt")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            let digits = |s: &str| s.bytes().map(|c| c - b'0').collect::<Vec<u8>>();
            let mut bits = [0u8; 16];
            bits.copy_from_slice(&digits(f[2]));
            Golden {
                msg: f[0].into(),
                bits,
                cw: digits(f[3]),
                tones: digits(f[4]),
                hash: f[5].parse().unwrap(),
            }
        })
        .collect()
}

#[test]
// Tests [@ANCHOR: msk40_hashlittle]
// Tests [@ANCHOR: msk40_call_hash]
// Tests [@ANCHOR: msk40_parse]
fn hash_and_message_bits_match_wsjtx() {
    let g = golden();
    assert_eq!(g.len(), 80);
    for e in &g {
        let (pair, rpt) = msk40::parse(&e.msg).unwrap();
        let ig = msk40::call_hash(&pair) * 16 + rpt as u16;
        assert_eq!(msk40::call_hash(&pair), e.hash, "{}", e.msg);
        let bits: Vec<u8> = (0..16).map(|i| ((ig >> i) & 1) as u8).collect();
        assert_eq!(bits, e.bits.to_vec(), "{}", e.msg);
    }
    // Case and blank runs do not matter.
    assert_eq!(
        msk40::call_hash("k1abc   w9xyz"),
        msk40::call_hash("K1ABC W9XYZ")
    );
}

#[test]
fn parse_rejects_what_is_not_a_short_message() {
    for bad in [
        "K1ABC W9XYZ +03",
        "<K1ABC W9XYZ> +07",
        "<K1ABC W9XYZ>",
        "<K1 W9> 73",
        "CQ K1ABC FN42",
    ] {
        assert!(msk40::parse(bad).is_none(), "{bad}");
        assert!(msk40::tones(bad).is_none(), "{bad}");
    }
    assert_eq!(REPORTS.len(), 16);
}

#[test]
// Tests [@ANCHOR: msk40_encode32]
fn codewords_match_wsjtx() {
    for e in &golden() {
        assert_eq!(msk40::encode32(&e.bits).to_vec(), e.cw, "{}", e.msg);
    }
}

#[test]
// Tests [@ANCHOR: msk40_tones_from_bits]
// Tests [@ANCHOR: msk40_tones]
fn tones_match_wsjtx() {
    for e in &golden() {
        assert_eq!(msk40::tones(&e.msg).unwrap().to_vec(), e.tones, "{}", e.msg);
        assert_eq!(
            msk40::tones_from_bits(&e.bits).to_vec(),
            e.tones,
            "{}",
            e.msg
        );
    }
}

#[test]
// Tests [@ANCHOR: msk40_bp_decode]
fn bp_decodes_clean_and_damaged_codewords() {
    for e in &golden() {
        let llr = |flip: &[usize]| {
            let mut l = [0f32; 32];
            for (i, v) in l.iter_mut().enumerate() {
                let one = (e.cw[i] == 1) != flip.contains(&i);
                *v = if one { 4.0 } else { -4.0 };
            }
            l
        };
        assert_eq!(msk40::bp_decode(&llr(&[]), 10), Some(e.bits), "{}", e.msg);
        assert_eq!(
            msk40::bp_decode(&llr(&[3, 20]), 10),
            Some(e.bits),
            "{}",
            e.msg
        );
    }
}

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

/// Noise standard deviation for peak amplitude 1 at `snr_db` in 2500 Hz.
fn sigma(snr_db: f32) -> f32 {
    (0.5 * (6000.0 / 2500.0) / 10f32.powf(snr_db / 10.0)).sqrt()
}

fn audio(msg: &str, centre: f64, frames: usize, lead: usize, trail: usize) -> Vec<f32> {
    let mut a = vec![0f32; lead];
    a.extend(msk40::modulate(
        &msk40::tones(msg).unwrap(),
        centre,
        1.0,
        frames,
    ));
    a.extend(std::iter::repeat_n(0.0, trail));
    a
}

#[test]
// Tests [@ANCHOR: msk40_decode]
// Tests [@ANCHOR: msk40_decoded_struct]
// Tests [@ANCHOR: msk40_frame_soft]
// Tests [@ANCHOR: msk40_finish]
// Tests [@ANCHOR: msk144_modulate_tones]
// Tests [@ANCHOR: msk40_modulate]
// Tests [@ANCHOR: ham_digital_modes:msk144_sync_template_for]
// Tests [@ANCHOR: ham_digital_modes:msk144_soft_bits_n]
// Tests [@ANCHOR: ham_digital_modes:msk144_fine_freq_gap]
fn clean_round_trip_at_any_offset_and_frequency() {
    let pairs = [("W1AW", "N0CALL"), ("K1ABC", "W9XYZ")];
    for (k, (msg, centre)) in [
        ("<K1ABC W9XYZ> R+03", 1500.0),
        ("<K1ABC W9XYZ> RRR", 1507.0),
        ("<K1ABC W9XYZ> -03", 1490.0),
        ("<W1AW N0CALL> 73", 1500.0),
    ]
    .iter()
    .enumerate()
    {
        let a = audio(msg, *centre, 8, 91 + 53 * k, 200);
        let d = msk40::decode(&a, 1500.0, 50.0, &pairs);
        assert!(!d.is_empty(), "{msg}");
        assert!(d.iter().all(|x| x.text == *msg), "{msg}: {d:?}");
        assert!(
            (d[0].freq_hz as f64 - centre).abs() < 3.0,
            "{msg} {}",
            d[0].freq_hz
        );
    }
}

#[test]
fn burst_in_noise_decodes_and_noise_alone_does_not() {
    let pairs = [("K1ABC", "W9XYZ")];
    let mut ok = 0;
    for trial in 0..20 {
        let mut rng = Rng(1000 + trial);
        let mut a = audio("<K1ABC W9XYZ> R+10", 1500.0, 12, 700, 300);
        let sg = sigma(6.0);
        for x in a.iter_mut() {
            *x += sg * rng.next();
        }
        if msk40::decode(&a, 1500.0, 50.0, &pairs)
            .iter()
            .any(|d| d.text == "<K1ABC W9XYZ> R+10")
        {
            ok += 1;
        }
    }
    assert!(ok >= 16, "{ok}/20 decoded at +6 dB");
    for trial in 0..30 {
        let mut rng = Rng(77 + trial);
        let a: Vec<f32> = (0..12000).map(|_| 0.5 * rng.next()).collect();
        assert!(msk40::decode(&a, 1500.0, 50.0, &pairs).is_empty());
    }
    // A pair that was not asked for is not returned.
    let a = audio("<K1ABC W9XYZ> 73", 1500.0, 8, 100, 100);
    assert!(msk40::decode(&a, 1500.0, 50.0, &[("W1AW", "N0CALL")]).is_empty());
}
