// SPDX-License-Identifier: AGPL-3.0-or-later
//! `hams_node_crl --call CALL --crl FILE --keys FILE [--upstream HOST:PORT] [--fetch CMD]`: subscribes to the CRL channels `hams.com/crl-identity`
//! and `hams.com/crl-relay` (HAM-0006 section 7.2) and writes the files `hams-ssh-certs` reads, beside `hams-ssh-fetch`: FILE.identity
//! and FILE.relay (PEM), their CRL numbers in FILE.identity.seq and FILE.relay.seq, and FILE (both lists). CMD (the HTTP download,
//! `hams-ssh-fetch`) runs when a newer version arrives without its file. Runs until stopped.

use base64::Engine;
use hams_net_bcast::crl_sub::{CrlSub, Got, Have, CHANNELS, REFRESH_S};
use hams_net_bcast::linkconf::issuer_keys;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const BEGIN: &str = "-----BEGIN X509 CRL-----";
const END: &str = "-----END X509 CRL-----";

// [@ANCHOR: hams_node_crl_path]
/// `FILE.identity` for the channel `crl-identity`, with `suffix` appended.
fn part(crl: &Path, name: &str, suffix: &str) -> PathBuf {
    let mut p = crl.as_os_str().to_owned();
    p.push(format!(".{}{suffix}", name.trim_start_matches("crl-")));
    p.into()
}

// [@ANCHOR: hams_node_crl_have]
/// What is held of a channel: the CRL number and the DER inside the PEM file.
fn have(crl: &Path, name: &str) -> Have {
    let der = std::fs::read_to_string(part(crl, name, ""))
        .ok()
        .and_then(|pem| {
            let body: String = pem
                .split(BEGIN)
                .nth(1)?
                .split(END)
                .next()?
                .split_whitespace()
                .collect();
            base64::engine::general_purpose::STANDARD.decode(body).ok()
        });
    let seq = std::fs::read_to_string(part(crl, name, ".seq"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    Have { seq, der }
}

// [@ANCHOR: hams_node_crl_write]
/// Replace `path` in one step.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".bcast-new");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

// [@ANCHOR: hams_node_crl_keep]
/// Keep a CRL: its PEM file, its number, then FILE as the concatenation of both lists.
fn keep(crl: &Path, name: &str, seq: u64, der: &[u8]) -> std::io::Result<()> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    let mut pem = format!("{BEGIN}\n");
    for line in b64.as_bytes().chunks(64) {
        pem.push_str(&String::from_utf8_lossy(line));
        pem.push('\n');
    }
    pem.push_str(END);
    pem.push('\n');
    write(&part(crl, name, ""), pem.as_bytes())?;
    write(&part(crl, name, ".seq"), format!("{seq}\n").as_bytes())?;
    let all: Vec<u8> = CHANNELS
        .iter()
        .flat_map(|n| std::fs::read(part(crl, n, "")).unwrap_or_default())
        .collect();
    write(crl, &all)
}

// [@ANCHOR: hams_node_crl_args_struct]
/// The command line.
struct Args {
    call: String,
    crl: PathBuf,
    keys: PathBuf,
    upstream: String,
    fetch: Option<String>,
}

// [@ANCHOR: hams_node_crl_args]
fn args(mut a: impl Iterator<Item = String>) -> Option<Args> {
    let (mut call, mut crl, mut keys, mut fetch) = (None, None, None, None);
    let mut upstream = "www.ham:8444".to_string();
    while let Some(k) = a.next() {
        let v = a.next()?;
        match k.as_str() {
            "--call" => call = Some(v),
            "--crl" => crl = Some(PathBuf::from(v)),
            "--keys" => keys = Some(PathBuf::from(v)),
            "--upstream" => upstream = v,
            "--fetch" => fetch = Some(v),
            _ => return None,
        }
    }
    Some(Args {
        call: call?,
        crl: crl?,
        keys: keys?,
        upstream,
        fetch,
    })
}

// [@ANCHOR: hams_node_crl_socket]
/// A socket of the upstream's address family, connected so that only its datagrams arrive.
fn connect(upstream: &str) -> Option<UdpSocket> {
    let to: SocketAddr = upstream.to_socket_addrs().ok()?.next()?;
    let from = if to.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let sock = UdpSocket::bind(from).ok()?;
    sock.connect(to).ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    Some(sock)
}

// [@ANCHOR: hams_node_crl_main]
fn main() {
    let Some(a) = args(std::env::args().skip(1)) else {
        eprintln!(
            "usage: hams_node_crl --call CALL --crl FILE --keys FILE [--upstream HOST:PORT] [--fetch CMD]"
        );
        std::process::exit(2);
    };
    let keys = std::fs::read_to_string(&a.keys)
        .map_err(|e| e.to_string())
        .and_then(|t| issuer_keys(&t));
    let keys = match keys {
        Ok(k) => k,
        Err(e) => {
            eprintln!("hams_node_crl: {}: {e}", a.keys.display());
            std::process::exit(1);
        }
    };
    let Some(sub) = CrlSub::new(&a.call, &keys) else {
        eprintln!("hams_node_crl: {}: not a callsign", a.call);
        std::process::exit(2);
    };
    run(&a, sub);
}

// [@ANCHOR: hams_node_crl_run]
/// A `SUB` for each channel every ten minutes (the upstream is resolved again each time), and what the upstream sends.
fn run(a: &Args, mut sub: CrlSub) {
    let mut sock: Option<UdpSocket> = None;
    let mut due = Instant::now();
    let mut buf = [0u8; 2048];
    loop {
        if Instant::now() >= due {
            sock = connect(&a.upstream);
            // no address yet (the network is still coming up): try again soon
            due = Instant::now() + Duration::from_secs(if sock.is_some() { REFRESH_S } else { 30 });
            if let Some(s) = &sock {
                for name in CHANNELS {
                    let _ = s.send(&sub.sub(name, have(&a.crl, name).seq));
                }
            }
        }
        let Some(s) = &sock else {
            std::thread::sleep(Duration::from_secs(5));
            continue;
        };
        let n = match s.recv(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) {
                    std::thread::sleep(Duration::from_secs(5)); // e.g. the upstream's port is closed for now
                }
                continue;
            }
        };
        match sub.handle(&buf[..n], |name| have(&a.crl, name)) {
            Got::Nothing => {}
            Got::Send(d) => {
                let _ = s.send(&d);
            }
            Got::Store { name, seq, der } => match keep(&a.crl, name, seq, &der) {
                Ok(()) => eprintln!("hams_node_crl: {name} {seq} received"),
                Err(e) => eprintln!("hams_node_crl: {name}: {e}"),
            },
            Got::Fetch => {
                if let Some(cmd) = &a.fetch {
                    let done = std::process::Command::new("sh").arg("-c").arg(cmd).status();
                    if !done.is_ok_and(|s| s.success()) {
                        eprintln!("hams_node_crl: the download command failed");
                    }
                }
            }
        }
    }
}
