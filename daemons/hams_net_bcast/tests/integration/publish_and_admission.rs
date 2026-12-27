#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The hub's own publish endpoint over a loopback socket, and the daemon's cert re-judging and re-presenting (HAM-0026).
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hams_net_bcast::daemon::*;
use hams_net_bcast::flood::{decode_frame, encode_frame, Wire};
use hams_net_bcast::local_publish::serve;
use hams_net_bcast::lsdb::Installer;
use hams_net_bcast::lsdb::Route;
use hams_net_bcast::router::Router;
use hams_net_bcast::routing::{parse_hub_list, Prefix};
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::cell::Cell;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::rc::Rc;

const LIST: &str = "hamlink-hubs 1\nhub AAA1 2001:db8:100::/56\nhub BBB1 2001:db8:200::/56\n";

struct NoRoutes;
impl Installer for NoRoutes {
    fn install(&mut self, _: &Route) -> Result<(), String> {
        Ok(())
    }
    fn remove(&mut self, _: &Prefix) -> Result<(), String> {
        Ok(())
    }
}

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn signer(_: &Message) -> Option<Signer> {
    Some(Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX,
        public_key: key()
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec(),
        callsign: String::new(),
    })
}

fn msg(ns: &str, name: &str, seq: u64, file: &[u8]) -> Message {
    let mut m = Message {
        channel: channel_id(ns, name),
        namespace: ns.into(),
        name: name.into(),
        seq,
        issued_at: 1,
        pub_call: ns.into(),
        file_sha256: sha256(file),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: [9; 32],
        payload: file.to_vec(),
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

fn daemon(
    me: &str,
    nbr: &str,
    nbr_addr: std::net::SocketAddr,
) -> (Daemon<NoRoutes>, std::net::SocketAddr) {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let a = s.local_addr().unwrap();
    let d = Daemon::new(
        me,
        s,
        vec![Neighbour {
            call: nbr.into(),
            addr: nbr_addr,
        }],
        Router::new(me, parse_hub_list(LIST.as_bytes()).unwrap(), NoRoutes),
        Box::new(signer),
        Box::new(|_, _| None),
        0,
    )
    .unwrap();
    (d, a)
}

/// One request through `serve`; the status line and the body.
fn ask(d: &mut Daemon<NoRoutes>, request: &[u8], half_close: bool) -> (String, String) {
    let (st, body) = ask_bytes(d, request, half_close);
    (st, String::from_utf8_lossy(&body).to_string())
}

fn ask_bytes(d: &mut Daemon<NoRoutes>, request: &[u8], half_close: bool) -> (String, Vec<u8>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    c.write_all(request).unwrap();
    if half_close {
        c.shutdown(Shutdown::Write).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
    serve(&l, d, 1);
    let mut out = Vec::new();
    c.read_to_end(&mut out).unwrap();
    let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&out[..at]).to_string();
    (
        head.lines().next().unwrap().to_string(),
        out[at + 4..].to_vec(),
    )
}

fn post(channel: &ChannelId, body: &str) -> Vec<u8> {
    format!(
        "POST /bcast/{} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}",
        hex(channel),
        body.len()
    )
    .into_bytes()
}

fn hex(c: &ChannelId) -> String {
    c.iter().map(|b| format!("{b:02x}")).collect()
}

fn json(head: &Message, file: &[u8]) -> String {
    format!(
        "{{\"chain_pem\":\"\",\"head\":\"{}\",\"file\":\"{}\"}}",
        B64.encode(encode(head)),
        B64.encode(file)
    )
}

// Tests [@ANCHOR: hams_net_local_publish_serve_one]
// Tests [@ANCHOR: hams_net_local_publish_serve]
// Tests [@ANCHOR: hams_net_daemon_inject]
// Tests [@ANCHOR: hams_net_daemon_head]
#[test]
fn the_hub_endpoint_answers_head_requests_and_takes_a_good_post_and_refuses_the_rest() {
    let (mut d, _) = daemon("AAA1", "BBB1", "127.0.0.1:9".parse().unwrap());
    let file = b"hub AAA1 2001:db8:100::/56\n";
    let m = msg("AAA1", "hamlink-route", 1, file);
    let ch = m.channel;
    let head_req = format!("GET /bcast/{}/head HTTP/1.0\r\n\r\n", hex(&ch));
    assert_eq!(
        ask(&mut d, head_req.as_bytes(), false).0,
        "HTTP/1.0 404 Not Found"
    );
    assert_eq!(
        ask(&mut d, b"GET /nope HTTP/1.0\r\n\r\n", false).0,
        "HTTP/1.0 404 Not Found"
    );
    let put = format!("PUT /bcast/{} HTTP/1.0\r\n\r\n", hex(&ch));
    assert_eq!(ask(&mut d, put.as_bytes(), false).0, "HTTP/1.0 405 Refused");
    assert_eq!(
        ask(&mut d, &post(&ch, "{}"), false).0,
        "HTTP/1.0 400 Refused"
    );
    let bad64 = "{\"chain_pem\":\"\",\"head\":\"!!\",\"file\":\"!!\"}";
    assert_eq!(
        ask(&mut d, &post(&ch, bad64), false).1,
        "head or file is not base64\n"
    );
    let nohead = format!(
        "{{\"chain_pem\":\"\",\"head\":\"{}\",\"file\":\"\"}}",
        B64.encode(b"junk")
    );
    assert_eq!(
        ask(&mut d, &post(&ch, &nohead), false).1,
        "the head does not decode\n"
    );
    let other = msg("BBB1", "hamlink-route", 1, file);
    assert_eq!(
        ask(&mut d, &post(&ch, &json(&other, file)), false).1,
        "the head is for another channel\n"
    );
    // a file that does not hash to the head is not accepted
    let mut headonly = msg("AAA1", "hamlink-route", 1, file);
    headonly.payload.clear();
    let sig: Signature = key().sign(&signing_bytes(&headonly));
    headonly.signature = sig.to_der().as_bytes().to_vec();
    let (st, _) = ask(&mut d, &post(&ch, &json(&headonly, b"other file")), false);
    assert_eq!(st, "HTTP/1.0 422 Refused");
    assert_eq!(
        ask(&mut d, head_req.as_bytes(), false).0,
        "HTTP/1.0 404 Not Found"
    );
    // a good one is accepted, the head is served, the next seq is for the publisher to take
    let (st, body) = ask(&mut d, &post(&ch, &json(&m, file)), false);
    assert_eq!(
        (st.as_str(), body.as_str()),
        ("HTTP/1.0 201 Created", "accepted\n")
    );
    let (st, body) = ask_bytes(&mut d, head_req.as_bytes(), false);
    assert_eq!(st, "HTTP/1.0 200 OK");
    assert_eq!(decode(&body).unwrap().seq, 1);
    assert_eq!(d.head(&ch).unwrap().seq, 1);
    // a connection that closes early is answered 400
    let (st, body) = ask(&mut d, b"POST /bcast/00 HTTP/1.0\r\nContent-Le", true);
    assert_eq!(
        (st.as_str(), body.as_str()),
        ("HTTP/1.0 400 Refused", "incomplete request\n")
    );
    let (st, _) = ask(
        &mut d,
        b"POST /bcast/00 HTTP/1.0\r\nContent-Length: 50\r\n\r\nabc",
        true,
    );
    assert_eq!(st, "HTTP/1.0 400 Refused");
    // too large: refused, and the endpoint still answers the next request
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let _ = c.write_all(&vec![b'a'; 300 * 1024]);
    std::thread::sleep(std::time::Duration::from_millis(50));
    serve(&l, &mut d, 1);
    let mut out = Vec::new();
    let _ = c.read_to_end(&mut out); // a reset may eat the 413
    assert!(out.is_empty() || String::from_utf8_lossy(&out).starts_with("HTTP/1.0 413"));
    assert_eq!(ask(&mut d, head_req.as_bytes(), false).0, "HTTP/1.0 200 OK");
}

// Tests [@ANCHOR: hams_net_local_publish_serve_one]
#[test]
fn a_content_length_no_request_could_hold_is_refused_and_the_endpoint_keeps_answering() {
    let (mut d, _) = daemon("AAA1", "BBB1", "127.0.0.1:9".parse().unwrap());
    for len in [usize::MAX, usize::MAX - 10, 256 * 1024] {
        let request = format!("POST /bcast/00 HTTP/1.0\r\nContent-Length: {len}\r\n\r\nabc");
        let (st, body) = ask(&mut d, request.as_bytes(), true);
        assert_eq!(
            (st.as_str(), body.as_str()),
            ("HTTP/1.0 413 Refused", "too large\n")
        );
    }
    assert_eq!(
        ask(&mut d, b"GET /nope HTTP/1.0\r\n\r\n", false).0,
        "HTTP/1.0 404 Not Found"
    );
}

// A hub with a neighbour that is up floods what its operator injects.
// Tests [@ANCHOR: hams_net_daemon_inject]
#[test]
fn an_injected_message_is_flooded_to_the_neighbours_that_are_up() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(std::time::Duration::from_millis(300)))
        .unwrap();
    let (mut d, _) = daemon("AAA1", "BBB1", peer.local_addr().unwrap());
    let file = b"hub AAA1 2001:db8:100::/56\n";
    assert!(d
        .inject(msg("AAA1", "hamlink-route", 1, file), file.to_vec(), 1)
        .is_ok());
    let mut buf = [0u8; 4096];
    let mut pushes = 0;
    while let Ok((n, _)) = peer.recv_from(&mut buf) {
        if let Some((_, Wire::Push(_))) = decode_frame(&buf[..n]) {
            pushes += 1;
        }
    }
    assert!(pushes >= 1, "the neighbour was told of the new head");
}

// Certificates are judged at every hello, so one revoked after admission cuts the neighbour off, and a router keeps presenting its own.
// Tests [@ANCHOR: hams_net_daemon_require_admission]
// Tests [@ANCHOR: hams_net_daemon_step]
// Tests [@ANCHOR: hams_net_daemon_present]
#[test]
fn a_certificate_revoked_after_admission_cuts_the_neighbour_off_and_the_chain_is_presented_every_hello(
) {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .unwrap();
    let (mut d, da) = daemon("AAA1", "BBB1", peer.local_addr().unwrap());
    let ok = Rc::new(Cell::new(true));
    let o = ok.clone();
    d.require_admission(&[0], Box::new(move |_, _, _| o.get()));
    d.present(vec![vec![1, 2, 3]]);
    let send = |w: &Wire| {
        peer.send_to(&encode_frame("BBB1", w), da).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let held = |d: &mut Daemon<NoRoutes>, name: &str| {
        d.router().node().file(&channel_id("BBB1", name)).is_some()
    };
    let push = |name: &str| Wire::Push(msg("BBB1", name, 1, b"x"));
    send(&Wire::Cert {
        chain: vec![vec![9]],
    });
    d.step(1).unwrap();
    send(&push("hamlink-route"));
    d.step(2).unwrap();
    assert!(held(&mut d, "hamlink-route"), "admitted, then heard");
    ok.set(false);
    send(&Wire::Cert {
        chain: vec![vec![9]],
    });
    d.step(3).unwrap();
    send(&push("hamlink-hub-revoked"));
    d.step(4).unwrap();
    assert!(
        !held(&mut d, "hamlink-hub-revoked"),
        "judged again at the hello, no longer admitted"
    );
    let mut buf = [0u8; 4096];
    while peer.recv_from(&mut buf).is_ok() {}
    d.step(3 + HELLO_SECS).unwrap();
    let mut chains = 0;
    while let Ok((n, _)) = peer.recv_from(&mut buf) {
        if let Some((_, Wire::Cert { chain })) = decode_frame(&buf[..n]) {
            assert_eq!(chain, vec![vec![1, 2, 3]]);
            chains += 1;
        }
    }
    assert_eq!(chains, 1, "the router presents its chain at the hello tick");
}
