// SPDX-License-Identifier: AGPL-3.0-or-later
//! End-to-end FT8/FT4 decode validation against the installed WSJT-X `jt9`, run only as a test
//! oracle. Per message type and SNR: several signals (own audio, frequency and time offsets)
//! plus noise in one slot; both decoders get the identical WAV. `#[ignore]`d (it takes minutes):
//! `FTX_VALIDATE_TRIALS=10 cargo test --release --test ftx_decode_validation -- --ignored --nocapture`
//! (`FTX_VALIDATE_MODE=FT8` or `FT4` runs one mode) prints one CSV row per mode/type/SNR. The always-on test checks the harness itself.
use ham_digital_modes::ft8::{encode_message, synthesize_waveform};
use ham_digital_modes::ftx::{ft4, ft4_rx, ft8_rx, message::unpack77, pack77};
use std::process::Command;

#[path = "common/testdir.rs"]
mod testdir_helper;

const TYPES: &[(&str, &[&str])] = &[
    (
        "standard",
        &[
            "CQ K1ABC FN42",
            "K1ABC W9XYZ -12",
            "W9XYZ K1ABC R-09",
            "CQ DX JA1ZZZ PM95",
        ],
    ),
    (
        "field_day",
        &[
            "WA9XYZ KA1ABC R 16A EMA",
            "K1ABC W9XYZ 1D NB",
            "W1AW/P K1ABC 17B SB",
            "K1ABC W9XYZ 32F DX",
        ],
    ),
    (
        "rtty_ru",
        &[
            "TU; W9XYZ K1ABC R 579 MA",
            "K1ABC G8ABC 559 0013",
            "TU; K6BP W1AW 599 CA",
            "W1AW K6BP R 559 0123",
        ],
    ),
    (
        "dxpedition",
        &[
            "K1ABC RR73; W9XYZ <KH1/KH7Z> -08",
            "W9XYZ RR73; K6BP <KH1/KH7Z> -14",
            "JA1ZZZ RR73; K1ABC <KH1/KH7Z> +02",
            "G4ABC RR73; W1AW <KH1/KH7Z> -20",
        ],
    ),
    (
        "telemetry",
        &[
            "0123456789ABCDEF01",
            "1A2B3C4D5E6F708192",
            "3FEDCBA9876543210F",
            "7FFFFFFFFFFFFFFFFF",
        ],
    ),
    (
        "eu_vhf",
        &[
            "<PA3XYZ> <G4ABC/P> R 590003 IO91NP",
            "<G4ABC/P> <PA3XYZ> 570012 JO22PQ",
            "<DL1ABC> <OZ2XYZ> 590045 JO55WM",
            "<F5XYZ> <ON4ABC/P> R 570111 JN29AB",
        ],
    ),
    (
        "nonstandard",
        &[
            "CQ PJ4/KA1ABC",
            "<WA9XYZ> PJ4/KA1ABC RR73",
            "PJ4/KA1ABC <W9XYZ> 73",
            "<K1ABC> PJ4/G8ABC RRR",
        ],
    ),
    (
        "hashed",
        &[
            "<K1ABC> W9XYZ -12",
            "W9XYZ <K1ABC> R-09",
            "<W9XYZ> K6BP RR73",
            "<KH1/KH7Z> W1AW -15",
        ],
    ),
];

fn gauss(n: usize, seed: &mut u64) -> Vec<f32> {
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

fn rnd(seed: &mut u64) -> f64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

/// Tone-0 frequencies spaced at least `gap` Hz apart, in 300..2700.
fn freqs(n: usize, gap: f64, seed: &mut u64) -> Vec<f64> {
    loop {
        let mut v: Vec<f64> = (0..n).map(|_| 300.0 + rnd(seed) * 2300.0).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if v.windows(2).all(|w| w[1] - w[0] >= gap) {
            return v;
        }
    }
}

struct Slot {
    wav: Vec<i16>,
    samples: Vec<f32>,
    want: Vec<String>,
}

fn make_slot(ft8: bool, msgs: &[&str], snr: f64, seed: u64) -> Slot {
    let n = if ft8 { 15 * 12000 } else { 90000 };
    let mut sd = seed;
    let mut x = vec![0.0f32; n];
    let fs = freqs(msgs.len(), if ft8 { 80.0 } else { 150.0 }, &mut sd);
    let amp = (2.0 * 2500.0 / 6000.0f64).sqrt() * 10f64.powf(snr / 20.0);
    let mut want = vec![];
    for (m, f0) in msgs.iter().zip(fs) {
        let dt = -0.3 + rnd(&mut sd) * 1.2;
        let (w, start) = if ft8 {
            let t = encode_message(m).unwrap();
            (
                synthesize_waveform(&t, 12000, f0 as f32).unwrap(),
                ((0.5 + dt) * 12000.0) as usize,
            )
        } else {
            (
                ft4::synthesize(m, f0).unwrap(),
                ((dt + 0.5) * 12000.0) as usize - ft4::NSPS,
            )
        };
        for (i, v) in w.iter().enumerate() {
            if start + i < n {
                x[start + i] += (*v as f64 * amp) as f32;
            }
        }
        want.push(unpack77(&pack77(m).unwrap()).unwrap());
    }
    for (a, b) in x.iter_mut().zip(gauss(n, &mut sd)) {
        *a += b;
    }
    let wav = x
        .iter()
        .map(|v| (v * 1500.0).clamp(-32768.0, 32767.0) as i16)
        .collect();
    Slot {
        wav,
        samples: x,
        want: want.iter().map(|w| norm(w)).collect(),
    }
}

fn write_wav(path: &std::path::Path, s: &[i16]) {
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend(((36 + s.len() * 2) as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(12000u32.to_le_bytes());
    b.extend(24000u32.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(((s.len() * 2) as u32).to_le_bytes());
    for v in s {
        b.extend(v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn oracle(ft8: bool, wav: &[i16], tag: &str) -> Vec<String> {
    let dir = testdir_helper::TestDir::new(tag);
    let f = dir.join("slot.wav");
    write_wav(&f, wav);
    let mut c = Command::new("jt9");
    // HOME inside the scratch directory: jt9 keeps its call-hash table between runs.
    c.current_dir(&*dir)
        .env("HOME", &*dir)
        .env("XDG_DATA_HOME", &*dir)
        .args(["-a", ".", "-t", ".", "-d", "3"]);
    if ft8 {
        c.arg("-8");
    } else {
        c.args(["-5", "-p", "7.5"]);
    }
    let out = c.arg(&f).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('<'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() > 5).then(|| norm(&f[5..].join(" ")))
        })
        .collect()
}

/// Compare texts the way the two decoders can legitimately differ: a hashed call is shown as
/// `<...>` until some message of the slot names it (the order decides), and the installed
/// (older) WSJT-X prints a telemetry message without its leading zeros (3.x keeps them).
fn norm(t: &str) -> String {
    let mut o = String::new();
    let mut in_hash = false;
    for c in t.chars() {
        match c {
            '<' => {
                in_hash = true;
                o.push_str("<>");
            }
            '>' => in_hash = false,
            _ if !in_hash => o.push(c),
            _ => {}
        }
    }
    if (17..=18).contains(&o.len()) && o.bytes().all(|b| b.is_ascii_hexdigit()) {
        o = o.trim_start_matches('0').to_string();
    }
    o
}

fn ours(ft8: bool, x: &[f32]) -> Vec<String> {
    if ft8 {
        ft8_rx::decode(x, 200.0, 3000.0)
            .into_iter()
            .map(|d| norm(&d.text))
            .collect()
    } else {
        ft4_rx::decode(x, 200.0, 3000.0)
            .into_iter()
            .map(|d| norm(&d.text))
            .collect()
    }
}

#[test]
fn harness_oracle_decodes_a_clean_slot() {
    if Command::new("jt9").arg("--help").output().is_err() {
        eprintln!("jt9 missing: skipped");
        return;
    }
    for ft8 in [true, false] {
        let s = make_slot(ft8, TYPES[0].1, -5.0, 1);
        assert_eq!(ours(ft8, &s.samples).len(), 4);
        let mut o = oracle(ft8, &s.wav, "harness");
        o.sort();
        let mut w = s.want.clone();
        w.sort();
        assert_eq!(o, w, "ft8={ft8}");
    }
}

#[test]
#[ignore]
fn decode_rates_against_wsjtx_oracle() {
    let trials: u64 = std::env::var("FTX_VALIDATE_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    println!("mode,type,snr,sent,ours_ok,oracle_ok,both,ours_false,oracle_false");
    let only = std::env::var("FTX_VALIDATE_MODE").unwrap_or_default();
    for ft8 in [true, false] {
        if !only.is_empty() && only != if ft8 { "FT8" } else { "FT4" } {
            continue;
        }
        for (ty, msgs) in TYPES {
            for snr in [-10.0, -12.0, -14.0, -16.0, -18.0, -20.0] {
                let seeds: Vec<u64> = (0..trials).collect();
                let rows: Vec<[usize; 6]> = std::thread::scope(|sc| {
                    let hs: Vec<_> = seeds
                        .chunks((trials as usize).div_ceil(6).max(1))
                        .map(|ch| {
                            sc.spawn(move || {
                                ch.iter()
                                    .map(|&t| {
                                        let s = make_slot(
                                            ft8,
                                            msgs,
                                            snr,
                                            1000 * t + (snr as i64).unsigned_abs() + 7,
                                        );
                                        let (a, b) =
                                            (ours(ft8, &s.samples), oracle(ft8, &s.wav, "val"));
                                        let ok = |d: &Vec<String>| {
                                            s.want.iter().filter(|w| d.contains(w)).count()
                                        };
                                        let fl = |d: &Vec<String>| {
                                            d.iter().filter(|x| !s.want.contains(x)).count()
                                        };
                                        let both = s
                                            .want
                                            .iter()
                                            .filter(|w| a.contains(w) && b.contains(w))
                                            .count();
                                        [ok(&a), ok(&b), both, fl(&a), fl(&b), 0]
                                    })
                                    .collect::<Vec<_>>()
                            })
                        })
                        .collect();
                    hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
                });
                let t = |i: usize| rows.iter().map(|r| r[i]).sum::<usize>();
                println!(
                    "{},{ty},{snr},{},{},{},{},{},{}",
                    if ft8 { "FT8" } else { "FT4" },
                    4 * trials,
                    t(0),
                    t(1),
                    t(2),
                    t(3),
                    t(4)
                );
            }
        }
    }
}

#[test]
#[ignore]
fn show_what_each_decoder_prints_for_every_type() {
    for ft8 in [true, false] {
        for (ty, msgs) in TYPES {
            let s = make_slot(ft8, msgs, -5.0, 3);
            let (mut a, mut b) = (ours(ft8, &s.samples), oracle(ft8, &s.wav, "show"));
            a.sort();
            b.sort();
            let mut w = s.want.clone();
            w.sort();
            let mark = |v: &Vec<String>| (v == &w).then_some("same").unwrap_or("DIFFERS");
            println!("ft8={ft8} {ty}: ours {} oracle {}", mark(&a), mark(&b));
            if a != w || b != w {
                println!("  want   {w:?}\n  ours   {a:?}\n  oracle {b:?}");
            }
        }
    }
}
