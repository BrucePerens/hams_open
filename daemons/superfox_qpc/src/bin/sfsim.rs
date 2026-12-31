// SPDX-License-Identifier: CC0-1.0
//! `sfsim --seed S --snr DB --channel awgn|DELAY_MS,SPREAD_HZ|noise|wrong|carrierDB OUTFILE.wav`
//!
//! Writes one period and prints its 50 information symbols (or `none` for noise / a signal that is not a
//! codeword).  The message, frequency (750 +- 5 Hz), time offset (+- 0.5 s), fading and noise all come from the
//! seed.  `wrong` keeps the sync tones and sends random data symbols.
//!
//! Further impairments, which leave the message, noise and fading of a seed as they were where possible:
//! `--foff HZ` (frequency 750 +- HZ), `--toff S` (start +- S), `--drift HZ` (linear change over the frame, random
//! sign), `--carriers N,DB` (steady tones anywhere in 500..2700 Hz), `--ft8 N,DB` (FT8 transmissions overlapping
//! the signal; levels DB relative to the SuperFox signal), `--ft8fade` (they fade too), `--errors N` and
//! `--erasures N` (N data symbols sent as a random tone, or not sent).

use superfox_qpc::{crc, sim, tones, SYNC_POSITIONS};

// [@ANCHOR: superfox_qpc_sfsim]
fn main() {
    let mut args = std::env::args().skip(1);
    let (mut seed, mut snr, mut channel, mut out) = (1u64, -12.0f64, "awgn".to_string(), None);
    let (mut foff, mut toff, mut drift) = (5.0f64, 0.5f64, 0.0f64);
    let (mut carriers, mut ft8, mut ft8fade) = ((0, 0.0), (0, 0.0), false);
    let (mut errors, mut erasures) = (0usize, 0usize);
    while let Some(a) = args.next() {
        let mut value = || args.next().expect("a value after the option");
        let number = |v: String| v.parse::<f64>().expect("a number");
        let pair = |v: String| {
            let (n, db) = v.split_once(',').expect("N,DB");
            (n.parse::<usize>().expect("N"), number(db.to_string()))
        };
        match a.as_str() {
            "--seed" => seed = value().parse().expect("--seed N"),
            "--snr" => snr = number(value()),
            "--channel" => channel = value(),
            "--foff" => foff = number(value()),
            "--toff" => toff = number(value()),
            "--drift" => drift = number(value()),
            "--carriers" => carriers = pair(value()),
            "--ft8" => ft8 = pair(value()),
            "--ft8fade" => ft8fade = true,
            "--errors" => errors = value().parse().expect("--errors N"),
            "--erasures" => erasures = value().parse().expect("--erasures N"),
            _ if a.starts_with("--") => panic!("unknown option {a}"),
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
    let f0 = 750.0 + 2.0 * foff * (rng.uniform() - 0.5);
    let dt = 2.0 * toff * (rng.uniform() - 0.5);
    // the impairments draw from their own generator
    let mut other = sim::Rng(seed ^ 0x6a09_e667_f3bc_c908);
    let mut extra = sim::Extra {
        drift: if other.next_u64() & 1 == 0 {
            drift
        } else {
            -drift
        },
        ..Default::default()
    };
    let mut data: Vec<usize> = (0..symbols.len())
        .filter(|n| !SYNC_POSITIONS.contains(&(n + 1)))
        .collect();
    for i in 0..(errors + erasures).min(data.len()) {
        let j = i + (other.next_u64() % (data.len() - i) as u64) as usize;
        data.swap(i, j);
        let n = data[i];
        if i < errors {
            // any tone but the right one
            symbols[n] = 1 + ((u64::from(symbols[n]) + other.next_u64() % 127) % 128) as u8;
        } else {
            extra.mute[n] = true;
        }
    }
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
    let mut audio = sim::period_with(signal, snr, f0, dt, fading, &extra, &mut rng);
    for _ in 0..carriers.0 {
        let freq = 500.0 + 2200.0 * other.uniform();
        sim::add_carrier(&mut audio, snr + carriers.1, freq);
    }
    let ft8_fading = ft8fade.then_some(sim::Fading {
        delay: 0.001,
        spread: 0.5,
    });
    for _ in 0..ft8.0 {
        // anywhere from just below the sync tone to the top of the signal
        let freq = f0 - 50.0 + 1550.0 * other.uniform();
        let lag = other.uniform() - 0.5;
        sim::add_ft8(&mut audio, snr + ft8.1, freq, lag, ft8_fading, &mut other);
    }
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
