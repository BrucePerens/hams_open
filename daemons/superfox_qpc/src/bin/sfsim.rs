// SPDX-License-Identifier: CC0-1.0
//! `sfsim --seed S --snr DB --channel awgn|DELAY_MS,SPREAD_HZ|noise|wrong|carrierDB OUTFILE.wav`
//!
//! Writes one period and prints its 50 information symbols (or `none` for noise / a signal that is not a
//! codeword).  The message, frequency (750 +- 5 Hz), time offset (+- 0.5 s), fading and noise all come from the
//! seed.  `wrong` keeps the sync tones and sends random data symbols.

use superfox_qpc::{crc, sim, tones, SYNC_POSITIONS};

// [@ANCHOR: superfox_qpc_sfsim]
fn main() {
    let mut args = std::env::args().skip(1);
    let (mut seed, mut snr, mut channel, mut out) = (1u64, -12.0f64, "awgn".to_string(), None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => seed = args.next().and_then(|v| v.parse().ok()).expect("--seed N"),
            "--snr" => snr = args.next().and_then(|v| v.parse().ok()).expect("--snr DB"),
            "--channel" => channel = args.next().expect("--channel C"),
            _ => out = Some(a),
        }
    }
    let out = out.expect("output file");
    let mut rng = sim::Rng(seed);
    // a standard message (type 0 in the last three payload bits) with random contents
    let mut payload: [u8; crc::PAYLOAD] = std::array::from_fn(|_| (rng.next_u64() & 0x7f) as u8);
    payload[crc::PAYLOAD - 1] &= 0x78;
    let info = crc::info_from_payload(&payload);
    let mut symbols = tones(&info);
    let f0 = 750.0 + 10.0 * (rng.uniform() - 0.5);
    let dt = rng.uniform() - 0.5;
    let mut fading = None;
    match channel.as_str() {
        "awgn" | "noise" => {}
        c if c.starts_with("carrier") => {}
        "wrong" => {
            for (n, t) in symbols.iter_mut().enumerate() {
                if !SYNC_POSITIONS.contains(&(n + 1)) {
                    *t = 1 + (rng.next_u64() & 0x7f) as u8;
                }
            }
        }
        other => {
            let (d, s) = other.split_once(',').expect("channel: DELAY_MS,SPREAD_HZ");
            fading = Some(sim::Fading {
                delay: d.parse::<f64>().expect("delay") / 1000.0,
                spread: s.parse().expect("spread"),
            });
        }
    }
    let signal = (channel != "noise").then_some(&symbols);
    let mut audio = sim::period(signal, snr, f0, dt, fading, &mut rng);
    // `carrierDB`: a steady carrier DB above the SuperFox signal, somewhere among its data tones
    if let Some(level) = channel.strip_prefix("carrier") {
        let level: f64 = level.parse().expect("carrierDB");
        sim::add_carrier(
            &mut audio,
            snr + level,
            f0 + 12000.0 / 1024.0 * (1.0 + 127.0 * rng.uniform()),
        );
    }
    std::fs::write(&out, sim::wav(&audio)).expect("write wav");
    if channel == "noise" || channel == "wrong" {
        println!("none");
    } else {
        println!("{}", info.map(|s| s.to_string()).join(" "));
    }
}
