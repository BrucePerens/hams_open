// SPDX-License-Identifier: CC0-1.0
//! `sfdecode [--f0 HZ] [--ftol HZ] [--list L] [--min-score X] FILE.wav ...`
//! Prints for each file `ok <50 information symbols> score=.. freq=.. dt=..` or `none`.

use superfox_qpc::rx::{decode_audio, Config};

// [@ANCHOR: superfox_qpc_sfdecode]
fn main() {
    let mut cfg = Config::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || {
            args.next()
                .and_then(|v| v.parse::<f32>().ok())
                .expect("a number after the option")
        };
        match a.as_str() {
            "--f0" => cfg.f0 = value(),
            "--ftol" => cfg.ftol = value(),
            "--list" => cfg.max_list = value() as usize,
            "--min-score" => cfg.min_score = value(),
            file => {
                let bytes = std::fs::read(file).expect("read wav");
                // 16 bit mono 12 kHz with the usual 44 byte header
                let audio: Vec<f32> = bytes[44..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| f32::from(i16::from_le_bytes(c)))
                    .collect();
                match decode_audio(&audio, &cfg) {
                    Some(d) => println!(
                        "ok {} score={:.2} freq={:.2} dt={:.3}",
                        d.info.map(|s| s.to_string()).join(" "),
                        d.score,
                        d.freq,
                        d.dt
                    ),
                    None => println!("none"),
                }
            }
        }
    }
}
