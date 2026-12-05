// SPDX-License-Identifier: LGPL-3.0-or-later

//! Oracle tool for the Mercury carousel ARQ: one end of a session driven by commands on stdin, one per line, each answered with the
//! actions taken, `NEXT` (the earliest deadline, 0 none), `STATE` and `OK`. The same protocol as `tools/mercury_oracle/arq_oracle.c`,
//! which runs Mercury's own carousel; `tools/mercury_oracle/arq_diff.py` runs both side by side. Offline: no audio, no radio.

use ham_digital_modes::mercury::arq::*;
use std::io::{BufRead, Write};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
        .collect()
}

// [@ANCHOR: mercury_arq_tool_main]
fn main() {
    let mut car: Option<Carousel> = None;
    let stdin = std::io::stdin();
    let mut so = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let w: Vec<&str> = line.split_whitespace().collect();
        if w.is_empty() {
            continue;
        }
        let num = |i: usize| -> u64 { w[i].parse().unwrap() };
        let mut peer_end = false;
        match w[0] {
            "init" => {
                car = Some(Carousel::new(&Config::floor_only(
                    w[1] == "M",
                    num(2),
                    num(3) as u32,
                    0,
                )));
            }
            "init2" => {
                // init2 M|S BW N32 KEY RXLV TXLV MAXLV DEAF PDEAF MYSNR PEERSNR MAXKD
                let f = |i: usize| -> f32 { w[i].parse().unwrap() };
                car = Some(Carousel::new(&Config {
                    master: w[1] == "M",
                    bw_hz: num(2) as u32,
                    floor_n32: num(3) != 0,
                    block_key: num(4) as u32,
                    rx_level: num(5) as usize,
                    tx_level: w[6].parse().unwrap(),
                    max_level: num(7) as usize,
                    deaf: num(8) as u8,
                    peer_deaf: num(9) as u8,
                    my_snr: f(10),
                    peer_snr: f(11),
                    max_keydown_ms: num(12) as u32,
                }));
            }
            "quit" => return,
            cmd => {
                let c = car.as_mut().expect("init first");
                match cmd {
                    "start" => c.start(num(1)),
                    "frame" => {
                        peer_end = c.on_frame(num(1), &unhex(w[3]), num(2), Mode::Mfsk, false, 0.0)
                    }
                    // framex NOW AGE MODE CTL SNR HEX
                    "framex" => {
                        let mode = Mode::from_name(w[3]).expect("mode name");
                        peer_end = c.on_frame(
                            num(1),
                            &unhex(w[6]),
                            num(2),
                            mode,
                            w[4] == "1",
                            w[5].parse().unwrap(),
                        )
                    }
                    "pattern" => c.on_pattern(num(1), num(2) as u8),
                    "txdone" => c.on_tx_done(num(1)),
                    "time" => c.on_time(num(1)),
                    "app" => {
                        c.app_write(&unhex(w[2]));
                        c.on_app_data(num(1));
                    }
                    "keyed" => c.keyed = num(1) as u8,
                    "wishend" => c.wish_end(),
                    "reqend" => c.request_end(),
                    _ => {}
                }
            }
        }
        if let Some(c) = car.as_mut() {
            for o in c.take_out() {
                match o {
                    Out::Keydown(fr) => {
                        writeln!(so, "KEYDOWN {}", fr.len()).unwrap();
                        for f in fr {
                            writeln!(so, "F {} {} {}", f.gap_ms, f.mode.name(), hex(&f.bytes))
                                .unwrap();
                        }
                    }
                    Out::Pattern(k) => writeln!(so, "PATTERN {k}").unwrap(),
                    Out::Bind(m) => writeln!(so, "BIND {}", m.name()).unwrap(),
                    Out::Deliver(b) => writeln!(so, "DELIVER {}", hex(&b)).unwrap(),
                    Out::Confirmed(n) => writeln!(so, "CONFIRM {n}").unwrap(),
                    Out::End => writeln!(so, "END").unwrap(),
                }
            }
            if peer_end {
                writeln!(so, "PEEREND").unwrap();
            }
            writeln!(so, "NEXT {}", c.next_deadline().unwrap_or(0)).unwrap();
            writeln!(so, "STATE {}", c.state_line()).unwrap();
            writeln!(so, "OK").unwrap();
            so.flush().unwrap();
        }
    }
}
