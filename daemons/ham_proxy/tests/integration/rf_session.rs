#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The RF link session (hams_com docs/design/RF_LINK_CALLSIGN_SESSION.md): callsign certificates on both sides, hello, frames,
//! identification.
use ham_proxy::callsign_cert::{ham_acceptor_mutual, station_connector, Station};
use ham_proxy::rf_session::{self, RfSession, ID_INTERVAL_SECS, MAX_FRAME};
use serde_json::{json, Value};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use crate::common::{make_ca, make_leaf, LISTENER, STATION};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// temp-dir-helper: the returned Scratch removes the directory when dropped
fn scratch(n: &str) -> Scratch {
    let d = std::env::temp_dir().join(format!("ham_proxy_rf_{n}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

type Pair = (PathBuf, PathBuf);

/// Server side `srv` (calls itself W1GW) in a thread; the client presents `cli` through `with`. Returns both results.
fn run<T>(
    ca: &Pair,
    srv: &Pair,
    cli: &Pair,
    with: impl FnOnce(&mut std::net::TcpStream, &openssl::ssl::SslConnector) -> T,
) -> (Result<RfSession, ham_proxy::ProxyError>, T) {
    let acc = ham_acceptor_mutual(&srv.0, &srv.1, &ca.0).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || rf_session::accept(&acc, l.accept().unwrap().0, "W1GW"));
    let conn = station_connector(&ca.0, &Station::load(&cli.0, &cli.1).unwrap()).unwrap();
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let t = with(&mut tcp, &conn);
    (h.join().unwrap(), t)
}

fn pair(d: &Scratch) -> (Pair, Pair, Pair) {
    let ca = make_ca(&d.0);
    let srv = make_leaf(&d.0, &ca, "srv", Some(STATION), Some("W1GW"));
    let cli = make_leaf(&d.0, &ca, "cli", Some(STATION), Some("W1NODE"));
    (ca, srv, cli)
}

fn frame(v: &Value) -> Vec<u8> {
    let b = serde_json::to_vec(v).unwrap();
    let mut o = (b.len() as u32).to_be_bytes().to_vec();
    o.extend(b);
    o
}

#[test]
fn two_stations_open_a_session_exchange_messages_identify_and_close() {
    // Tests [@ANCHOR: ham_proxy_rf_session]
    // Tests [@ANCHOR: ham_proxy_rf_accept]
    // Tests [@ANCHOR: ham_proxy_rf_connect]
    // Tests [@ANCHOR: ham_proxy_rf_send]
    // Tests [@ANCHOR: ham_proxy_rf_recv]
    // Tests [@ANCHOR: ham_proxy_rf_identify]
    // Tests [@ANCHOR: ham_proxy_rf_close]
    // Tests [@ANCHOR: ham_proxy_rf_utc]
    // Tests [@ANCHOR: ham_proxy_rf_slot]
    // Tests [@ANCHOR: ham_proxy_rf_take_slot]
    // Tests [@ANCHOR: ham_proxy_rf_start]
    // Tests [@ANCHOR: ham_proxy_rf_write_frame]
    // Tests [@ANCHOR: ham_proxy_rf_read_frame]
    // Tests [@ANCHOR: ham_proxy_rf_identify_now]
    let d = scratch("ok");
    let (ca, srv, cli) = pair(&d);
    let (s, c) = run(&ca, &srv, &cli, |tcp, conn| {
        rf_session::connect(conn, tcp.try_clone().unwrap(), "w1node").unwrap()
    });
    let (mut s, mut c) = (s.unwrap(), c);
    assert_eq!(s.peer_callsign(), "W1NODE");
    assert_eq!(c.peer_callsign(), "W1GW");
    assert!(s.records()[0].ends_with("W1GW -> W1NODE session open"));
    c.send(&json!({"event": "x"})).unwrap();
    assert_eq!(s.recv().unwrap(), json!({"event": "x"}));
    // identification is due only after ten minutes
    let now = Instant::now();
    assert!(!c.identify_if_due(now).unwrap());
    assert!(c
        .identify_if_due(now + Duration::from_secs(ID_INTERVAL_SECS + 1))
        .unwrap());
    c.send(&json!({"event": "y"})).unwrap();
    assert_eq!(s.recv().unwrap(), json!({"event": "y"}));
    assert!(s.records().iter().any(|r| r.ends_with("W1NODE id")));
    c.close().unwrap();
    assert!(s.recv().is_err()); // the closing id is recorded, then the link ends
    assert_eq!(
        s.records()
            .iter()
            .filter(|r| r.ends_with("W1NODE id"))
            .count(),
        2
    );
}

#[test]
fn a_listener_certificate_is_refused_before_any_frame() {
    // Tests [@ANCHOR: ham_proxy_rf_accept]
    let d = scratch("swl");
    let ca = make_ca(&d.0);
    let srv = make_leaf(&d.0, &ca, "srv", Some(STATION), Some("W1GW"));
    let swl = make_leaf(&d.0, &ca, "swl", Some(LISTENER), None);
    assert!(Station::load(&swl.0, &swl.1).is_err());
    let nocall = make_leaf(&d.0, &ca, "nocall", Some(STATION), None);
    assert!(Station::load(&nocall.0, &nocall.1).is_err());
    // A client that skips Station (plain integrity-only connector with a listener certificate) fails the server's check.
    let acc = ham_acceptor_mutual(&srv.0, &srv.1, &ca.0).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || rf_session::accept(&acc, l.accept().unwrap().0, "W1GW").is_err());
    let b = ham_proxy::ham_connector(&ca.0).unwrap();
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = b.connect("localhost", tcp); // no client certificate: the acceptor requires one
    assert!(h.join().unwrap());
}

#[test]
fn a_hello_naming_another_callsign_closes_the_session() {
    // Tests [@ANCHOR: ham_proxy_rf_accept]
    let d = scratch("hello");
    let (ca, srv, cli) = pair(&d);
    let (s, ()) = run(&ca, &srv, &cli, |tcp, conn| {
        let mut t = conn.connect("localhost", tcp.try_clone().unwrap()).unwrap();
        t.write_all(&frame(
            &json!({"hello": "hamlink-rf/1", "callsign": "K1XYZ"}),
        ))
        .unwrap();
        t.flush().unwrap();
    });
    assert!(s.is_err());
}

#[test]
fn a_frame_with_a_secret_or_too_large_or_not_json_ends_the_session() {
    // Tests [@ANCHOR: ham_proxy_rf_recv]
    // Tests [@ANCHOR: ham_proxy_rf_send]
    let d = scratch("frames");
    let (ca, srv, cli) = pair(&d);
    for bad in 0..3 {
        let (s, ()) = run(&ca, &srv, &cli, |tcp, conn| {
            let mut t = conn.connect("localhost", tcp.try_clone().unwrap()).unwrap();
            t.write_all(&frame(
                &json!({"hello": "hamlink-rf/1", "callsign": "W1NODE"}),
            ))
            .unwrap();
            let mut hello = [0u8; 4];
            std::io::Read::read_exact(&mut t, &mut hello).unwrap();
            let mut body = vec![0u8; u32::from_be_bytes(hello) as usize];
            std::io::Read::read_exact(&mut t, &mut body).unwrap();
            match bad {
                0 => t
                    .write_all(&frame(&json!({"a": {"Password": "x"}})))
                    .unwrap(),
                1 => t
                    .write_all(&((MAX_FRAME as u32) + 1).to_be_bytes())
                    .unwrap(),
                _ => t.write_all(&[0, 0, 0, 3, b'n', b'o', b'!']).unwrap(),
            }
            t.flush().unwrap();
        });
        // the session is open; reading the bad frame fails. The thread above already finished, so recv sees it at once.
        let mut s = s.unwrap();
        assert!(s.recv().is_err(), "case {bad}");
    }
}

#[test]
fn a_message_with_a_secret_is_not_sent() {
    // Tests [@ANCHOR: ham_proxy_rf_carries_secret]
    // Tests [@ANCHOR: ham_proxy_rf_send]
    let d = scratch("nosend");
    let (ca, srv, cli) = pair(&d);
    let (_s, c) = run(&ca, &srv, &cli, |tcp, conn| {
        rf_session::connect(conn, tcp.try_clone().unwrap(), "W1NODE").unwrap()
    });
    let mut c = c;
    assert!(c.send(&json!({"x": [{"private_key": "..."}]})).is_err());
    assert!(c.send(&json!([1])).is_err());
}

#[test]
fn stations_whose_certificates_carry_no_host_name_open_a_session() {
    // Tests [@ANCHOR: ham_proxy_rf_connect]
    let d = scratch("nosan");
    let srv = crate::common::station_cert_without_san(&d.0, "srv", "W1GW");
    let cli = crate::common::station_cert_without_san(&d.0, "cli", "W1NODE");
    let acc = ham_acceptor_mutual(&srv.0, &srv.1, &cli.0).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || rf_session::accept(&acc, l.accept().unwrap().0, "W1GW"));
    let conn = station_connector(&srv.0, &Station::load(&cli.0, &cli.1).unwrap()).unwrap();
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let c = rf_session::connect(&conn, tcp, "W1NODE").unwrap();
    assert_eq!(c.peer_callsign(), "W1GW");
    assert_eq!(h.join().unwrap().unwrap().peer_callsign(), "W1NODE");
}

/// An intermediate CA signed by `root`: (certificate, key).
fn make_intermediate(d: &std::path::Path, root: &Pair) -> Pair {
    let (c, k, r) = (d.join("int.pem"), d.join("int.key"), d.join("int.csr"));
    let run = crate::common::run;
    run(std::process::Command::new("openssl")
        .args([
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-subj",
            "/CN=test ham issuing ca",
        ])
        .arg("-keyout")
        .arg(&k)
        .arg("-out")
        .arg(&r));
    let ef = d.join("int.ext");
    std::fs::write(
        &ef,
        "basicConstraints=critical,CA:TRUE\nkeyUsage=keyCertSign,cRLSign\n",
    )
    .unwrap();
    run(std::process::Command::new("openssl")
        .args(["x509", "-req", "-days", "2", "-CAcreateserial"])
        .arg("-in")
        .arg(&r)
        .arg("-CA")
        .arg(&root.0)
        .arg("-CAkey")
        .arg(&root.1)
        .arg("-extfile")
        .arg(&ef)
        .arg("-out")
        .arg(&c));
    (c, k)
}

#[test]
fn a_station_whose_certificate_file_holds_a_chain_presents_all_of_it() {
    // Tests [@ANCHOR: ham_proxy_station_load]
    // Tests [@ANCHOR: ham_proxy_station_present]
    // The peer trusts only the root; the station leaf is issued by an intermediate that only the file's chain supplies.
    let d = scratch("stchain");
    let root = make_ca(&d.0);
    let int = make_intermediate(&d.0, &root);
    let srv = make_leaf(&d.0, &root, "srv", Some(STATION), Some("W1GW"));
    let cli = make_leaf(&d.0, &int, "cli", Some(STATION), Some("W1NODE"));
    let both = format!(
        "{}{}",
        std::fs::read_to_string(&cli.0).unwrap(),
        std::fs::read_to_string(&int.0).unwrap()
    );
    std::fs::write(&cli.0, both).unwrap();
    let (s, c) = run(&root, &srv, &cli, |tcp, conn| {
        rf_session::connect(conn, tcp.try_clone().unwrap(), "W1NODE").unwrap()
    });
    assert_eq!(s.unwrap().peer_callsign(), "W1NODE");
    assert_eq!(c.peer_callsign(), "W1GW");
}

#[test]
fn the_session_exposes_the_certificate_chain_the_peer_presented() {
    // Tests [@ANCHOR: ham_proxy_rf_peer_chain_pem]
    // Tests [@ANCHOR: ham_proxy_rf_presented_chain_pem]
    let d = scratch("chain");
    let (ca, srv, cli) = pair(&d);
    let (s, c) = run(&ca, &srv, &cli, |tcp, conn| {
        rf_session::connect(conn, tcp.try_clone().unwrap(), "W1NODE").unwrap()
    });
    let (s, c) = (s.unwrap(), c);
    // Each side sees the other's leaf first, and no certificate twice.
    for (sess, leaf) in [(&s, &cli.0), (&c, &srv.0)] {
        let pem = sess.peer_chain_pem();
        let first = pem
            .split_inclusive("-----END CERTIFICATE-----\n")
            .next()
            .unwrap();
        assert_eq!(first.trim(), std::fs::read_to_string(leaf).unwrap().trim());
        let n = pem.matches("-----BEGIN CERTIFICATE-----").count();
        let unique: std::collections::HashSet<_> = pem.split("-----END CERTIFICATE-----").collect();
        assert_eq!(unique.len(), n + 1, "no duplicate certificate");
    }
}
