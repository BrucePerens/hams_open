// SPDX-License-Identifier: AGPL-3.0-or-later

//! Oracle tool for the Mercury MFSK mode (`mod2k` and `demod2k`: the same in the MFSK2K geometry; `mod500`, `demod500`, `modpat500` and
//! `detect500` in MFSK500's): `mod HEX OUT [LEAD_S]` writes the burst for a payload (hex, up to 98 bytes) as mono s32
//! little-endian at 8000 Hz (Mercury's FIFO audio format); `modpat ack|break|hail OUT`; `demod IN` decodes a file of that format
//! (`demod IN SEED` takes only frames whose check holds with that session seed; `mod HEX OUT LEAD SEED` XORs the seed in; `accept ... BW MFSK_ONLY floor` is an
//! ACCEPT of a floor-only callee) and prints the 100 byte frame as hex (exit 1 if none) and, on stderr, a CALL or ACCEPT it holds; `arith TEXT`; `call|accept OUT SESSION A B BW`. Offline files only: no audio device, no PTT.

use ham_digital_modes::mercury::mfsk::*;
use ham_digital_modes::mercury::{connect, ofdm, patterns, psk};

// [@ANCHOR: mercury_mfsk_tool_write_s32]
fn write_s32(path: &str, x: &[i16], lead: usize) -> Result<(), String> {
    let mut b = Vec::new();
    for _ in 0..lead {
        b.extend_from_slice(&0i32.to_le_bytes());
    }
    for &v in x {
        b.extend_from_slice(&((v as i32) << 16).to_le_bytes());
    }
    std::fs::write(path, b).map_err(|e| format!("{path}: {e}"))
}

fn read_s32(path: &str) -> Result<Vec<i16>, String> {
    Ok(std::fs::read(path)
        .map_err(|e| format!("{path}: {e}"))?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| (i32::from_le_bytes(*c) >> 16) as i16)
        .collect())
}

/// Argument `i`, or an error naming what is missing.
fn arg<'a>(a: &'a [String], i: usize, what: &str) -> Result<&'a str, String> {
    a.get(i)
        .map(String::as_str)
        .ok_or(format!("missing {what}"))
}

/// A number from the command line.
fn num<T: std::str::FromStr>(s: &str, what: &str) -> Result<T, String> {
    s.parse()
        .map_err(|_| format!("{what}: not a number: {s:?}"))
}

/// Bytes from hex digits (an even number of them).
// [@ANCHOR: mercury_mfsk_tool_hex]
fn hex(s: &str) -> Result<Vec<u8>, String> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("not hex bytes: {s:?}"));
    }
    Ok((0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap_or(0))
        .collect())
}

/// Seconds of lead silence as samples.
// [@ANCHOR: mercury_mfsk_tool_lead]
fn lead(a: &[String], i: usize) -> Result<usize, String> {
    match a.get(i) {
        Some(s) => {
            let v: f64 = num(s, "LEAD_S")?;
            if !(0.0..=3600.0).contains(&v) {
                return Err(format!("LEAD_S out of range: {s}"));
            }
            Ok((v * FS) as usize)
        }
        None => Ok(0),
    }
}

fn psk_mode(name: &str) -> Result<psk::Psk, String> {
    psk::level_by_name(name)
        .map(psk::Psk::new)
        .ok_or(format!("unknown PSK frame {name:?}"))
}

fn ofdm_mode(name: &str) -> Result<&'static ofdm::Mode, String> {
    ofdm::mode_by_name(name).ok_or(format!("unknown mode {name:?}"))
}

/// An ACK list and a BREAK list.
// [@ANCHOR: mercury_mfsk_tool_lists_type]
type Lists = ([usize; 8], [usize; 8]);

/// The session's ACK and BREAK lists for a KEY argument (`None` without one, or when the key has none).
// [@ANCHOR: mercury_mfsk_tool_session_lists]
fn session_lists(key: Option<&String>) -> Result<Option<Lists>, String> {
    Ok(match key {
        Some(k) => patterns::session_patterns(num(k, "KEY")?),
        None => None,
    })
}

// [@ANCHOR: mercury_mfsk_tool_main]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    match run(&a) {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("mercury-mfsk-tool: {e}");
            eprintln!("usage: mod|mod2k|mod500 HEX OUT [LEAD_S [SEED]] | demod2k|demod500 IN [SEED] | modpat|modpat500 ack|break|hail OUT [KEY] | demod IN [SEED] | detect|detect500 IN [KEY] | omod MODE HEX OUT [LEAD_S [PRIOR_HEX]] | odemod MODE IN | omodes | odigest MODE | pmod MODE HEX OUT [LEAD_S [SEED]] | pdemod MODE IN [SEED] | pmodes | arith TEXT | call|accept OUT SESSION A B BW [mfsk_only [floor]] | patterns ARG...");
            std::process::exit(2);
        }
    }
}

/// The geometry a command names by its suffix: `2k` MFSK2K, `500` MFSK500, else the floor.
// [@ANCHOR: mercury_mfsk_tool_geom_of]
fn geom_of(cmd: &str) -> &'static Geom {
    if cmd.ends_with("2k") {
        &W2
    } else if cmd.ends_with("500") {
        &N500
    } else {
        &FLOOR
    }
}

/// One command; `Ok(false)` when a decode found nothing (exit 1), `Err` for bad input (exit 2).
// [@ANCHOR: mercury_mfsk_tool_run]
fn run(a: &[String]) -> Result<bool, String> {
    match a.get(1).map(String::as_str) {
        Some(cmd @ ("mod" | "mod2k" | "mod500")) => {
            let g = geom_of(cmd);
            let payload = hex(arg(a, 2, "HEX")?)?;
            let out = arg(a, 3, "OUT")?;
            let lead = lead(a, 4)?;
            let seed = match a.get(5) {
                Some(s) => num::<u16>(s, "SEED")?,
                None => 0,
            };
            write_s32(out, &modulate_in(g, &make_frame(&payload, seed)), lead)?;
        }
        // omod MODE HEX OUT [LEAD_S [PRIOR_HEX]]: an OFDM data mode's burst for a payload (hex, zero filled to the mode's size). The
        // transmit filter keeps its state from burst to burst, so PRIOR_HEX names the payload sent just before (not written).
        Some("omod") => {
            let mode = ofdm_mode(arg(a, 2, "MODE")?)?;
            let payload = hex(arg(a, 3, "HEX")?)?;
            let out = arg(a, 4, "OUT")?;
            let lead = lead(a, 5)?;
            let mut tx = ofdm::Tx::new(mode);
            if let Some(prior) = a.get(6) {
                let prior = hex(prior)?;
                tx.burst(&ofdm::make_frame(mode, &prior, 0));
            }
            write_s32(out, &tx.burst(&ofdm::make_frame(mode, &payload, 0)), lead)?;
        }
        // odemod MODE IN: decodes an OFDM data mode's burst file; prints the frame (payload and CRC) as hex, exit 1 if none.
        Some("odemod") => {
            let mode = ofdm_mode(arg(a, 2, "MODE")?)?;
            let x = read_s32(arg(a, 3, "IN")?)?;
            match ofdm::Tx::new(mode).demodulate(&x, 0, true) {
                Some(d) => println!(
                    "{}",
                    d.frame
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                ),
                None => return Ok(false),
            }
        }
        // pmod NAME HEX OUT [LEAD_S [SEED]]: a PSK frame (PSK3 or PSKC) for a payload (hex, zero filled), CRC XORed with SEED.
        Some("pmod") => {
            let m = psk_mode(arg(a, 2, "MODE")?)?;
            let payload = hex(arg(a, 3, "HEX")?)?;
            let out = arg(a, 4, "OUT")?;
            let lead = lead(a, 5)?;
            let seed = match a.get(6) {
                Some(s) => num::<u16>(s, "SEED")?,
                None => 0,
            };
            write_s32(out, &m.modulate(&m.make_frame(&payload, seed)), lead)?;
        }
        // pdemod NAME IN [SEED]: decodes a PSK frame file; prints the frame (payload and CRC) as hex and, on stderr, the burst S/N
        // reading; exit 1 if none. Without SEED the plain CRC only; with it the seeded CRC or the plain one.
        Some("pdemod") => {
            let m = psk_mode(arg(a, 2, "MODE")?)?;
            let x = read_s32(arg(a, 3, "IN")?)?;
            let seed = match a.get(4) {
                Some(s) => num::<u16>(s, "SEED")?,
                None => 0,
            };
            match m.demod(&x, seed, true) {
                Some(d) => {
                    println!(
                        "{}",
                        d.frame
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>()
                    );
                    eprintln!(
                        "snr {:.2} raw {:.2} seeded {}",
                        d.snr_db, d.raw_snr_db, d.seeded
                    );
                }
                None => return Ok(false),
            }
        }
        // pmodes: the PSK frames, one per line: NAME MERCURY_MODE FRAME_BYTES (payload plus CRC) SAMPLES.
        Some("pmodes") => {
            for l in [&psk::PSK3, &psk::PSKC] {
                let m = psk::Psk::new(l);
                println!(
                    "{} {} {} {}",
                    l.name,
                    l.mode_number,
                    m.frame_bytes(),
                    m.tx_samples()
                );
            }
        }
        // omodes: the registered OFDM modes, one per line: NAME INDEX FRAME_BYTES (payload plus CRC) BURST_SAMPLES.
        Some("omodes") => {
            for m in ofdm::MODES {
                let mut tx = ofdm::Tx::new(m);
                let n = tx.burst(&ofdm::make_frame(m, &[], 0)).len();
                println!("{} {} {} {}", m.name, m.index, m.frame_bytes(), n);
            }
        }
        // odigest NAME: 32 samples of the burst for the fixed test payload (what mercury_ofdm_tests.rs pins).
        Some("odigest") => {
            let m = ofdm_mode(arg(a, 2, "MODE")?)?;
            let b = ofdm::Tx::new(m).burst(&ofdm::make_frame(m, &ofdm::test_payload(m), 0));
            println!("{:?}", ofdm::fingerprint(&b));
        }
        // modpat ack|break|hail OUT [KEY]: the pattern, with the session's lists when KEY (the session seed) is given.
        Some(cmd @ ("modpat" | "modpat500")) => {
            let sess = session_lists(a.get(4))?;
            let out = arg(a, 3, "OUT")?;
            let l = match (arg(a, 2, "ack|break|hail")?, sess) {
                ("ack", Some((ack, _))) => ack,
                ("break", Some((_, brk))) => brk,
                ("ack", None) => ACK_TONES,
                ("break", None) => BREAK_TONES,
                _ => HAIL_TONES,
            };
            write_s32(out, &pattern_in(geom_of(cmd), &l), 0)?;
        }
        // detect IN [KEY]: which pattern a file holds: `ack`, `break` or `none`, with the scores.
        Some(cmd @ ("detect" | "detect500")) => {
            let x = read_s32(arg(a, 2, "IN")?)?;
            let (ack, brk) = session_lists(a.get(3))?.unwrap_or((ACK_TONES, BREAK_TONES));
            let (sa, sb) = (
                patterns::detect_in(geom_of(cmd), &x, &ack).0,
                patterns::detect_in(geom_of(cmd), &x, &brk).0,
            );
            let kind = if sa >= 8 && sa >= sb {
                "ack"
            } else if sb >= 8 {
                "break"
            } else {
                "none"
            };
            println!("{kind} {sa} {sb}");
        }
        // arith TEXT: the coded callsign as hex.
        Some("arith") => println!(
            "{}",
            connect::arith_encode(arg(a, 2, "TEXT")?)
                .unwrap_or_default()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ),
        // call|accept OUT SESSION CALLER CALLED BW [mfsk_only]: a CALL or ACCEPT frame as a burst (accept: nonce 0x1234, rung 3, SNR 5 dB).
        Some(kind @ ("call" | "accept")) => {
            let out = arg(a, 2, "OUT")?;
            let session = num(arg(a, 3, "SESSION")?, "SESSION")?;
            let (ca, cb) = (arg(a, 4, "callsign A")?, arg(a, 5, "callsign B")?);
            let bw = num(arg(a, 6, "BW")?, "BW")?;
            let only = a.get(7).is_some();
            let f = if kind == "call" {
                connect::build_call(session, ca, cb, bw, only)
            } else {
                connect::build_accept(
                    session,
                    ca,
                    cb,
                    bw,
                    if a.get(8).is_some() { 0 } else { 3 },
                    a.get(8).is_some(),
                    Some(5.0),
                    0x1234,
                    only,
                )
            }
            .ok_or("no such frame (unknown bandwidth or callsign too long)")?;
            write_s32(out, &modulate(&make_frame(&f, 0)), 0)?;
        }
        // patterns ARG...: for a number its session ACK and BREAK lists (the global ones when none), else a callsign's directed HAIL tones; then the NAV lists.
        Some("patterns") => {
            for arg in &a[2..] {
                if arg.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                    let (ack, brk) = patterns::session_patterns(num(arg, "KEY")?)
                        .unwrap_or((ACK_TONES, BREAK_TONES));
                    let j = |l: [usize; 8]| {
                        l.iter()
                            .map(|t| t.to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    };
                    println!("S {arg} {} | {}", j(ack), j(brk));
                } else {
                    let t = patterns::hail_directed_tones(arg);
                    println!(
                        "H {arg} {}",
                        t.iter()
                            .map(|t| t.to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                }
            }
            for (k, l) in patterns::nav_tones().iter().enumerate() {
                println!(
                    "N {k} {} {}",
                    l.iter()
                        .map(|t| t.to_string())
                        .collect::<Vec<_>>()
                        .join(" "),
                    patterns::nav_class_ms(k)
                );
            }
        }
        Some(cmd @ ("demod" | "demod2k" | "demod500")) => match demodulate_in(
            geom_of(cmd),
            &read_s32(arg(a, 2, "IN")?)?,
            match a.get(3) {
                Some(s) => num::<u16>(s, "SEED")?,
                None => 0,
            },
            a.get(3).is_none(),
        ) {
            Some(d) => {
                println!(
                    "{} {} {:.3}",
                    d.frame
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>(),
                    d.start,
                    d.metric
                );
                if let Some(c) = connect::parse(&d.frame) {
                    eprintln!("{c:?}");
                }
            }
            None => return Ok(false),
        },
        Some(c) => return Err(format!("unknown command {c:?}")),
        None => return Err("no command".into()),
    }
    Ok(true)
}
