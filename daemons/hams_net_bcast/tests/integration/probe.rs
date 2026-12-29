//! The AREDN reachability probe over loopback: both legs pass against a running server, and a dead port names the leg.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::probe::*;
use std::net::{TcpListener, UdpSocket};
use std::time::Duration;

const W: Duration = Duration::from_millis(500);

/// A loopback TCP address that refuses connections for as long as the returned stream lives. It is the local port of a
/// connected client: nothing listens on it, and `bind(0)` cannot hand it to a test running in parallel, which it can
/// with the port of a listener that was bound and dropped.
fn refused_tcp() -> (std::net::SocketAddr, std::net::TcpStream, TcpListener) {
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    let held = std::net::TcpStream::connect(peer.local_addr().unwrap()).unwrap();
    (held.local_addr().unwrap(), held, peer)
}

// Tests [@ANCHOR: hams_net_probe_serve_udp]
// Tests [@ANCHOR: hams_net_probe_check_udp]
#[test]
fn udp_echo_passes() {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = s.local_addr().unwrap();
    let h = std::thread::spawn(move || serve_udp(&s, Some(1)));
    assert_eq!(check_udp(addr, W), Ok(()));
    h.join().unwrap().unwrap();
}

// Tests [@ANCHOR: hams_net_probe_check_udp]
#[test]
fn udp_silence_names_the_leg() {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap(); // bound, never answers
    let e = check_udp(s.local_addr().unwrap(), Duration::from_millis(100)).unwrap_err();
    assert!(e.starts_with("udp: no echo"), "{e}");
}

// Tests [@ANCHOR: hams_net_probe_serve_http]
// Tests [@ANCHOR: hams_net_probe_check_http]
#[test]
fn http_head_passes_and_other_path_is_404() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let h = std::thread::spawn(move || serve_http(&l, Some(2)));
    assert_eq!(check_http(addr, W), Ok(()));
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.write_all(b"GET /other HTTP/1.0\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.0 404"), "{out}");
    h.join().unwrap().unwrap();
}

// Tests [@ANCHOR: hams_net_probe_answer]
#[test]
fn http_server_outlives_a_silent_client() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    // A silent client: the server's five second read times out on it, then it must still serve.
    let silent = std::net::TcpStream::connect(addr).unwrap();
    let h = std::thread::spawn(move || serve_http(&l, Some(1)));
    assert_eq!(check_http(addr, Duration::from_secs(20)), Ok(()));
    h.join().unwrap().unwrap();
    drop(silent);
}

// Tests [@ANCHOR: hams_net_probe_check_http]
#[test]
fn http_refused_names_the_leg() {
    let (addr, _held, _peer) = refused_tcp();
    let e = check_http(addr, W).unwrap_err();
    assert!(e.starts_with("tcp: connect"), "{e}");
}

// Tests [@ANCHOR: hams_net_probe_main]
#[test]
fn binary_usage_and_failing_check() {
    let bin = env!("CARGO_BIN_EXE_hams_net_probe");
    let o = std::process::Command::new(bin).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let u = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (addr, _held, _peer) = refused_tcp();
    let (up, tp) = (u.local_addr().unwrap().port(), addr.port());
    let o = std::process::Command::new(bin)
        .args(["check", "127.0.0.1", &up.to_string(), &tp.to_string()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("udp FAIL") && out.contains("http FAIL"),
        "{out}"
    );
}
