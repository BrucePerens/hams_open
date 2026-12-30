//! hams_rf_tap: copies the radio interfaces' IP packets to public collectors (HAM-0031).
//! Usage: hams_rf_tap --callsign CALL --iface RF... --uplink IF --collector HOST:PORT... [--buffer BYTES]
mod net;

use hams_rf_tap::redact::Redactor;
use hams_rf_tap::{header, packet_block, Packet, Ring};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Without an acknowledgement for this long the connection is made again.
const STALLED: Duration = Duration::from_secs(20);
/// Packets sent and not yet acknowledged.
const WINDOW: usize = 512;

// [@ANCHOR: hams_rf_tap_config]
struct Config {
    callsign: String,
    ifaces: Vec<String>,
    uplink: String,
    collectors: Vec<String>,
    buffer: usize,
}

fn usage() -> ! {
    eprintln!("usage: hams_rf_tap --callsign CALL --iface RF... --uplink IF --collector HOST:PORT... [--buffer BYTES]");
    std::process::exit(2);
}

// [@ANCHOR: hams_rf_tap_args]
fn config() -> Config {
    let mut c = Config {
        callsign: String::new(),
        ifaces: Vec::new(),
        uplink: String::new(),
        collectors: Vec::new(),
        buffer: 4 << 20,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let Some(v) = args.next() else { usage() };
        match a.as_str() {
            "--callsign" => c.callsign = v,
            "--iface" => c.ifaces.push(v),
            "--uplink" => c.uplink = v,
            "--collector" => c.collectors.push(v),
            "--buffer" => c.buffer = v.parse().unwrap_or_else(|_| usage()),
            _ => usage(),
        }
    }
    if c.callsign.is_empty()
        || c.ifaces.is_empty()
        || c.uplink.is_empty()
        || c.collectors.is_empty()
    {
        usage();
    }
    // The stream never goes over RF.
    if c.ifaces.contains(&c.uplink) {
        eprintln!("hams_rf_tap: the uplink {} is a radio interface", c.uplink);
        std::process::exit(2);
    }
    c
}

/// Reads one radio interface for ever, opening it again when it goes away and comes back.
// [@ANCHOR: hams_rf_tap_capture]
fn capture(index: u32, name: &str, ring: &Ring) {
    let mut buf = vec![0u8; hams_rf_tap::SNAPLEN];
    let mut said = false;
    let mut redactor = Redactor::default();
    loop {
        let socket = match net::Capture::open(name) {
            Ok(s) => s,
            Err(e) => {
                if !said {
                    eprintln!("hams_rf_tap: {name}: {e} (trying again)");
                    said = true;
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        said = false;
        loop {
            match socket.recv(&mut buf) {
                Ok(Some((n, outbound))) => {
                    let redacted = redactor.redact(&mut buf[..n]);
                    ring.push(Packet {
                        iface: index,
                        micros: SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map_or(0, |d| d.as_micros() as u64),
                        outbound,
                        lost: socket.lost(),
                        redacted,
                        data: buf[..n].to_vec(),
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("hams_rf_tap: {name}: {e}");
                    std::thread::sleep(Duration::from_secs(1));
                    break;
                }
            }
        }
    }
}

/// One connection to a collector. `from` is the first packet not yet acknowledged; it only moves on an acknowledgement
/// (the collector answers with the number of packets it has received, 8 bytes, little endian).
// [@ANCHOR: hams_rf_tap_stream]
fn stream(c: &Config, collector: &str, ring: &Ring, from: &mut u64) -> std::io::Result<()> {
    let mut s = net::connect(collector, &c.uplink)?;
    s.write_all(&header(&c.callsign, &c.ifaces))?;
    let mut next = *from;
    let mut sent: VecDeque<u64> = VecDeque::new();
    let mut acked = 0u64;
    let mut ack = Vec::new();
    let mut heard = Instant::now();
    loop {
        if sent.len() < WINDOW {
            let wait = Duration::from_millis(100);
            if let Some((seq, skipped, p)) = ring.next(next, wait) {
                if sent.is_empty() {
                    heard = Instant::now();
                }
                s.write_all(&packet_block(&p, skipped + p.lost))?;
                sent.push_back(seq);
                next = seq + 1;
            }
        }
        // Do not wait for the acknowledgement unless the window is full.
        s.set_nonblocking(sent.len() < WINDOW)?;
        let mut got = [0u8; 512];
        match s.read(&mut got) {
            Ok(0) => return Err(std::io::Error::other("closed by the collector")),
            Ok(n) => ack.extend_from_slice(&got[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
        s.set_nonblocking(false)?;
        while let Some((word, _)) = ack.split_first_chunk::<8>() {
            let total = u64::from_le_bytes(*word);
            ack.drain(..8);
            while acked < total {
                let Some(seq) = sent.pop_front() else { break };
                *from = seq + 1;
                acked += 1;
                heard = Instant::now();
            }
        }
        if !sent.is_empty() && heard.elapsed() > STALLED {
            return Err(std::io::Error::other("no acknowledgement"));
        }
    }
}

// [@ANCHOR: hams_rf_tap_main]
fn main() {
    let c = Arc::new(config());
    let ring = Arc::new(Ring::new(c.buffer));
    for (index, name) in c.ifaces.iter().enumerate() {
        let (name, ring) = (name.clone(), Arc::clone(&ring));
        std::thread::spawn(move || capture(index as u32, &name, &ring));
    }
    for collector in c.collectors.clone() {
        let (c, ring) = (Arc::clone(&c), Arc::clone(&ring));
        std::thread::spawn(move || {
            let mut from = 0;
            let mut last = String::new();
            loop {
                if let Err(e) = stream(&c, &collector, &ring, &mut from) {
                    let e = e.to_string();
                    if e != last {
                        eprintln!("hams_rf_tap: {collector}: {e}");
                        last = e;
                    }
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
    }
    loop {
        std::thread::park();
    }
}
