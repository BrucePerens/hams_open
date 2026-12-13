//! Reachability probe for two hosts behind two AREDN nodes (design note section 4): does a UDP datagram reach the peer's
//! gossip port and come back, and does an HTTP `GET /bcast/probe/head` return the fixed answer. The peer runs `serve`,
//! the other host runs `check`; a failure names the leg that did not pass so the node firewall rule to add is clear.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

/// What the HTTP leg of the probe must return.
pub const HEAD_BODY: &str = "hams-net-probe-ok";

/// The probe datagram; the server answers with the same bytes.
pub const PING: &[u8] = b"hams-net-probe-ping";

// [@ANCHOR: hams_net_probe_serve_udp]
/// Echo every datagram on `sock` back to its sender, `count` times (a test or a one-shot lab run; `None` forever).
pub fn serve_udp(sock: &UdpSocket, count: Option<usize>) -> std::io::Result<()> {
    let mut buf = [0u8; 1500];
    let mut n = 0;
    while count.is_none_or(|c| n < c) {
        let (len, from) = sock.recv_from(&mut buf)?;
        sock.send_to(&buf[..len], from)?;
        n += 1;
    }
    Ok(())
}

// [@ANCHOR: hams_net_probe_serve_http]
/// Answer `count` requests (`None` forever): `GET /bcast/probe/head` gets [`HEAD_BODY`], anything else 404.
pub fn serve_http(l: &TcpListener, count: Option<usize>) -> std::io::Result<()> {
    let mut n = 0;
    while count.is_none_or(|c| n < c) {
        let (s, _) = l.accept()?;
        // One client that says nothing or goes away (a port scanner) must not end the probe server.
        if let Err(e) = answer(s) {
            eprintln!("http: client dropped: {e}");
            continue;
        }
        n += 1;
    }
    Ok(())
}

// [@ANCHOR: hams_net_probe_answer]
/// Read one request and write its answer.
fn answer(mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut req = [0u8; 1024];
    let len = s.read(&mut req)?;
    let ok = req[..len].starts_with(b"GET /bcast/probe/head ");
    let (status, body) = if ok {
        ("200 OK", HEAD_BODY)
    } else {
        ("404 Not Found", "")
    };
    write!(
        s,
        "HTTP/1.0 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

// [@ANCHOR: hams_net_probe_check_udp]
/// Send [`PING`] to `peer` and wait `wait` for the echo. `Err` carries the reason for the report.
pub fn check_udp(peer: SocketAddr, wait: Duration) -> Result<(), String> {
    let bind = if peer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let s = UdpSocket::bind(bind).map_err(|e| format!("bind: {e}"))?;
    s.set_read_timeout(Some(wait)).map_err(|e| e.to_string())?;
    s.send_to(PING, peer).map_err(|e| format!("send: {e}"))?;
    let mut buf = [0u8; 1500];
    match s.recv_from(&mut buf) {
        Ok((n, _)) if &buf[..n] == PING => Ok(()),
        Ok(_) => Err("udp: reply differs from the ping".into()),
        Err(e) => Err(format!(
            "udp: no echo from {peer} within {wait:?} ({e}); the node firewall or route drops it"
        )),
    }
}

// [@ANCHOR: hams_net_probe_check_http]
/// `GET /bcast/probe/head` from `peer` over TCP; the body must be [`HEAD_BODY`].
pub fn check_http(peer: SocketAddr, wait: Duration) -> Result<(), String> {
    let mut s =
        TcpStream::connect_timeout(&peer, wait).map_err(|e| format!("tcp: connect {peer}: {e}"))?;
    s.set_read_timeout(Some(wait)).map_err(|e| e.to_string())?;
    write!(s, "GET /bcast/probe/head HTTP/1.0\r\nHost: probe\r\n\r\n")
        .map_err(|e| format!("tcp: send: {e}"))?;
    let mut out = String::new();
    s.read_to_string(&mut out)
        .map_err(|e| format!("tcp: read: {e}"))?;
    let body = out.split("\r\n\r\n").nth(1).unwrap_or("");
    if out.starts_with("HTTP/1.0 200") && body == HEAD_BODY {
        Ok(())
    } else {
        Err(format!(
            "tcp: unexpected answer {:?}",
            out.lines().next().unwrap_or("")
        ))
    }
}
