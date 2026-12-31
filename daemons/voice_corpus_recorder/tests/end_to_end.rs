// SPDX-License-Identifier: AGPL-3.0-or-later
//! The recorder against a fake `radiod` on loopback multicast (TTL 0): the fake's 20 m spectrum has one SSB voice
//! hump, it acknowledges channel commands and sends 16-bit PCM for every audio channel. The recorder must open a
//! voice channel on the hump, write a segment with its sidecar, keep its FT8 channels alive, and remove everything
//! when stopped.

// Tests [@ANCHOR: vcr_run_shared]
// Tests [@ANCHOR: vcr_run_lock]
// Tests [@ANCHOR: vcr_run_free_gb]
// Tests [@ANCHOR: vcr_run_audio_cmd]
// Tests [@ANCHOR: vcr_run_control_loop]
// Tests [@ANCHOR: vcr_run_audio_loop]
// Tests [@ANCHOR: vcr_run_run]
// Tests [@ANCHOR: vcr_main]

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../src/testdir.rs"]
mod testdir;

use radiod_client::tlv::{parse, ty, Kind};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use voice_corpus_recorder::config;

fn join(group: Ipv4Addr, port: u16) -> UdpSocket {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).unwrap();
    s.set_reuse_address(true).unwrap();
    s.set_reuse_port(true).unwrap();
    s.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())
        .unwrap();
    s.join_multicast_v4(&group, &Ipv4Addr::LOCALHOST).unwrap();
    s.set_multicast_if_v4(&Ipv4Addr::LOCALHOST).unwrap();
    s.set_multicast_ttl_v4(0).unwrap();
    s.set_multicast_loop_v4(true).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    s.into()
}

fn tlv(out: &mut Vec<u8>, t: u8, v: &[u8]) {
    out.push(t);
    if v.len() < 128 {
        out.push(v.len() as u8);
    } else {
        out.push(0x84);
        out.extend_from_slice(&(v.len() as u32).to_be_bytes());
    }
    out.extend_from_slice(v);
}

#[derive(Clone, Default)]
struct Chan {
    freq: f64,
    spectrum: bool,
    bins: u64,
    bin_hz: f32,
}

/// Starts the fake; returns its channel table (live channels by SSRC) and the stop flag.
fn fake(
    status: (Ipv4Addr, u16),
    data: (Ipv4Addr, u16),
) -> (Arc<Mutex<HashMap<u32, Chan>>>, Arc<AtomicBool>) {
    let chans: Arc<Mutex<HashMap<u32, Chan>>> = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let (c2, s2) = (chans.clone(), stop.clone());
    let sock = join(status.0, status.1);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 65_536];
        while !s2.load(Ordering::Relaxed) {
            let Ok(n) = sock.recv(&mut buf) else { continue };
            let Ok((Kind::Command, e)) = parse(&buf[..n]) else {
                continue;
            };
            let find = |t: u8| e.iter().find(|x| x.ty == t);
            let uint = |t: u8| find(t).and_then(|x| x.uint().ok());
            let ssrc = uint(ty::OUTPUT_SSRC).unwrap_or(0) as u32;
            let tag = uint(ty::COMMAND_TAG).unwrap_or(0) as u32;
            let mut map = c2.lock().unwrap();
            if uint(ty::LIFETIME) == Some(1) {
                map.remove(&ssrc);
                continue;
            }
            let c = map.entry(ssrc).or_default();
            if let Some(f) = find(ty::RADIO_FREQUENCY).and_then(|x| x.f64().ok()) {
                c.freq = f;
            }
            if let Some(v) = uint(ty::BIN_COUNT) {
                c.bins = v;
                c.spectrum = true;
            }
            if let Some(v) = find(ty::RESOLUTION_BW).and_then(|x| x.f32().ok()) {
                c.bin_hz = v;
            }
            let c = c.clone();
            drop(map);
            let mut r = vec![0u8];
            tlv(&mut r, ty::OUTPUT_SSRC, &ssrc.to_be_bytes());
            tlv(&mut r, ty::COMMAND_TAG, &tag.to_be_bytes());
            tlv(&mut r, ty::RADIO_FREQUENCY, &c.freq.to_bits().to_be_bytes());
            if c.spectrum {
                let n = c.bins as usize;
                // DC first, then positive, then negative frequencies; -120 dB floor, a +25 dB hump for 14.2503 to
                // 14.2528 MHz when the centre is 20 m's.
                let mut v = Vec::with_capacity(n * 4);
                for i in 0..n {
                    let k = if i < n / 2 {
                        i as f64
                    } else {
                        i as f64 - n as f64
                    };
                    let hz = c.freq + k * f64::from(c.bin_hz);
                    let db: f32 = if (14_250_300.0..=14_252_800.0).contains(&hz) {
                        -95.0
                    } else {
                        -120.0
                    };
                    v.extend_from_slice(&10f32.powf(db / 10.0).to_be_bytes());
                }
                tlv(&mut r, ty::DEMOD_TYPE, &[3]);
                tlv(&mut r, ty::BIN_COUNT, &(n as u32).to_be_bytes());
                tlv(&mut r, ty::RESOLUTION_BW, &c.bin_hz.to_be_bytes());
                tlv(&mut r, ty::BIN_DATA, &v);
            } else {
                tlv(&mut r, ty::RTP_PT, &[122]);
                tlv(&mut r, ty::OUTPUT_ENCODING, &[2]);
                tlv(&mut r, ty::OUTPUT_CHANNELS, &[1]);
                tlv(&mut r, ty::OUTPUT_SAMPRATE, &12_000u32.to_be_bytes());
            }
            r.push(ty::EOL);
            let _ = sock.send_to(&r, SocketAddrV4::new(status.0, status.1));
        }
    });
    let (c3, s3) = (chans.clone(), stop.clone());
    let dsock = join(data.0, data.1);
    std::thread::spawn(move || {
        let mut seq: u16 = 0;
        while !s3.load(Ordering::Relaxed) {
            let list: Vec<u32> = c3
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, c)| !c.spectrum)
                .map(|(k, _)| *k)
                .collect();
            for ssrc in list {
                let mut p = vec![0x80, 122];
                p.extend_from_slice(&seq.to_be_bytes());
                p.extend_from_slice(&(u32::from(seq) * 240).to_be_bytes());
                p.extend_from_slice(&ssrc.to_be_bytes());
                for i in 0..240 {
                    p.extend_from_slice(&((1000.0 * (i as f32 * 0.3).sin()) as i16).to_be_bytes());
                }
                let _ = dsock.send_to(&p, SocketAddrV4::new(data.0, data.1));
            }
            seq = seq.wrapping_add(1);
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    (chans, stop)
}

#[test]
fn records_a_voice_segment_from_the_spectrum_and_cleans_up() {
    // Below the ephemeral range (32768 up): another test's port-0 socket there made the bind fail with AddrInUse (2026-12-31).
    let port = 21_000 + (std::process::id() % 1000) as u16 * 2;
    let (sg, dg) = (
        Ipv4Addr::new(239, 255, 91, 7),
        Ipv4Addr::new(239, 255, 92, 7),
    );
    let (chans, fake_stop) = fake((sg, port), (dg, port + 1));
    let out = testdir::TestDir::new("e2e");
    let cfg = config::parse(&serde_json::json!({
        "status_group": sg.to_string(), "status_port": port, "data_group": dg.to_string(), "data_port": port + 1,
        "out_dir": out.to_str().unwrap(), "flac": false, "min_segment_s": 1, "min_free_gb": 0,
        "poll_interval_s": 0.5, "ssrc_base": 0xF100_0000u32,
        "bands": [{"name": "20m", "low_hz": 14.15e6, "high_hz": 14.35e6, "sideband": "usb"}],
        "ft8": [{"band": "20m", "dial_hz": 14.074e6}],
    }))
    .unwrap();
    assert!(voice_corpus_recorder::run::free_gb(&std::env::temp_dir()).is_some());
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let t = std::thread::spawn(move || voice_corpus_recorder::run::run(cfg, s2));
    std::thread::sleep(Duration::from_secs(5));
    {
        let m = chans.lock().unwrap();
        assert!(m.contains_key(&0xF100_0100), "FT8 channel open");
        assert!(
            m.get(&0xF100_1000).is_some_and(|c| c.freq == 14_250_000.0),
            "voice channel on the hump"
        );
    }
    stop.store(true, Ordering::Relaxed);
    t.join().unwrap().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(chans.lock().unwrap().is_empty(), "every channel removed");
    fake_stop.store(true, Ordering::Relaxed);
    let sides: Vec<_> = walk(&out)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    assert_eq!(sides.len(), 1, "{sides:?}");
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&sides[0]).unwrap()).unwrap();
    assert_eq!(
        (
            v["band"].as_str(),
            v["mode"].as_str(),
            v["dial_hz"].as_f64()
        ),
        (Some("20m"), Some("usb"), Some(14_250_000.0))
    );
    assert!(v["duration_s"].as_f64().unwrap() > 2.0, "{v}");
    let wav = std::fs::read(sides[0].with_extension("wav")).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    // The binary: --check prints the parsed configuration; no file is a usage error.
    let exe = env!("CARGO_BIN_EXE_voice_corpus_recorder");
    let cfgdir = testdir::TestDir::new("e2e_cfg");
    let cfgfile = cfgdir.join("cfg.json");
    std::fs::write(&cfgfile, r#"{"site": "x"}"#).unwrap();
    let o = std::process::Command::new(exe)
        .arg("--check")
        .arg(&cfgfile)
        .output()
        .unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("site: \"x\""));
    assert_eq!(
        std::process::Command::new(exe)
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

fn walk(d: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            v.extend(walk(&p));
        } else {
            v.push(p);
        }
    }
    v
}
