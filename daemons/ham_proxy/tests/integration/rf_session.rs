#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The RF link session (docs/design/RF_LINK_CALLSIGN_SESSION.md): refusals happen in the handshake, before any application byte; the
//! hello must match the certificate; an encrypting suite is refused; frames that carry secrets close the session.
use ham_proxy::callsign_cert::{ham_acceptor_mutual, station_connector, Station};
use ham_proxy::rf_session::RfSession;
use openssl::ssl::{SslAcceptor, SslConnector};
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use crate::common;
use common::{make_ca, make_leaf, LICENSED, LISTENER, STATION};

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

type Outcome = mpsc::Receiver<Result<(String, String), String>>;

/// Accepts one connection as station `own`; reports the session result as text and the first message (or the error).
fn serve(acc: SslAcceptor, own: &'static str) -> (u16, Outcome) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if let Ok((tcp, _)) = l.accept() {
            let r = RfSession::accept(&acc, tcp, own)
                .map_err(|e| format!("{e:?}"))
                .and_then(|mut s| {
                    let m = s.recv().map_err(|e| format!("{e:?}"))?;
                    let _ = s.send(&json!({"ack": true}));
                    Ok((s.peer().to_string(), m.to_string()))
                });
            let _ = tx.send(r);
        }
    });
    (port, rx)
}

fn pair(
    d: &Scratch,
    srv: (Option<&str>, Option<&str>),
    cli: (Option<&str>, Option<&str>),
) -> (SslAcceptor, SslConnector) {
    let ca = make_ca(&d.0);
    let s = make_leaf(&d.0, &ca, "srv", srv.0, srv.1);
    let c = make_leaf(&d.0, &ca, "cli", cli.0, cli.1);
    let acc = ham_acceptor_mutual(&s.0, &s.1, &ca.0).unwrap();
    // A listener or callsign-less client certificate cannot even be loaded as a Station; the test then builds the connector by hand.
    let conn = match Station::load(&c.0, &c.1) {
        Ok(st) => station_connector(&ca.0, &st).unwrap(),
        Err(_) => {
            let mut b =
                openssl::ssl::SslConnector::builder(openssl::ssl::SslMethod::tls_client()).unwrap();
            b.set_ca_file(&ca.0).unwrap();
            b.set_certificate_file(&c.0, openssl::ssl::SslFiletype::PEM)
                .unwrap();
            b.set_private_key_file(&c.1, openssl::ssl::SslFiletype::PEM)
                .unwrap();
            b.set_cipher_list("NULL-SHA256:@SECLEVEL=0").unwrap();
            b.build()
        }
    };
    (acc, conn)
}

#[test]
fn two_stations_open_a_session_and_exchange_a_message() {
    // Tests [@ANCHOR: ham_proxy_rf_session]
    // Tests [@ANCHOR: ham_proxy_rf_session_open]
    // Tests [@ANCHOR: ham_proxy_rf_session_accept]
    // Tests [@ANCHOR: ham_proxy_rf_session_connect]
    // Tests [@ANCHOR: ham_proxy_rf_session_send]
    // Tests [@ANCHOR: ham_proxy_rf_session_recv]
    // Tests [@ANCHOR: ham_proxy_rf_session_identify_due]
    // Tests [@ANCHOR: ham_proxy_rf_session_close]
    let d = scratch("ok");
    let (acc, conn) = pair(
        &d,
        (Some(STATION), Some("W1GW")),
        (Some(STATION), Some("W1NODE")),
    );
    let (port, rx) = serve(acc, "W1GW");
    let mut s = RfSession::connect(
        &conn,
        TcpStream::connect(("127.0.0.1", port)).unwrap(),
        "W1NODE",
    )
    .unwrap();
    assert_eq!(s.peer(), "W1GW");
    s.send(&json!({"event": 1})).unwrap();
    // Not due yet; the identification frame is only sent every ten minutes.
    s.identify_due().unwrap();
    assert_eq!(s.recv().unwrap(), json!({"ack": true}));
    let (peer, msg) = rx.recv().unwrap().unwrap();
    assert_eq!(peer, "W1NODE");
    assert_eq!(msg, json!({"event": 1}).to_string());
    let log = s.close();
    assert!(log[0].contains("W1NODE -> W1GW session open"), "{log:?}");
    assert!(log.last().unwrap().contains("session closed"));
}

#[test]
fn a_listener_or_callsignless_peer_is_refused_before_any_byte() {
    // Tests [@ANCHOR: ham_proxy_rf_session_accept]
    for (name, cli) in [
        ("swl", (Some(LISTENER), None)),
        ("swl_call", (Some(LISTENER), Some("W1AW"))),
        ("nocall", (Some(STATION), None)),
        ("nopolicy", (None, Some("W1AW"))),
    ] {
        let d = scratch(name);
        let (acc, conn) = pair(&d, (Some(STATION), Some("W1GW")), cli);
        let (port, rx) = serve(acc, "W1GW");
        let r = RfSession::connect(
            &conn,
            TcpStream::connect(("127.0.0.1", port)).unwrap(),
            "W1AW",
        );
        // The server side never gets as far as a hello; the client sees the failure at its first read.
        assert!(r.is_err(), "{name}");
        assert!(rx.recv().unwrap().is_err(), "{name}");
    }
}

#[test]
fn a_licensed_member_certificate_is_a_valid_peer() {
    // Tests [@ANCHOR: ham_proxy_rf_session_connect]
    let d = scratch("member");
    let (acc, conn) = pair(
        &d,
        (Some(STATION), Some("W1GW")),
        (Some(LICENSED), Some("K6BP")),
    );
    let (port, rx) = serve(acc, "W1GW");
    let mut s = RfSession::connect(
        &conn,
        TcpStream::connect(("127.0.0.1", port)).unwrap(),
        "K6BP",
    )
    .unwrap();
    s.send(&json!({"x": 1})).unwrap();
    assert_eq!(rx.recv().unwrap().unwrap().0, "K6BP");
}

#[test]
fn a_hello_that_differs_from_the_certificate_closes_the_session() {
    // Tests [@ANCHOR: ham_proxy_rf_session_open]
    let d = scratch("hello");
    let (acc, conn) = pair(
        &d,
        (Some(STATION), Some("W1GW")),
        (Some(STATION), Some("W1NODE")),
    );
    let (port, rx) = serve(acc, "W1GW");
    // A raw TLS client that claims another callsign in its hello.
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut cfg = conn.configure().unwrap();
    cfg.set_verify_hostname(false);
    cfg.set_use_server_name_indication(false);
    let mut t = cfg.connect("", tcp).unwrap();
    let body = br#"{"hello":"hamlink-rf/1","callsign":"N0FAKE"}"#;
    t.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
    t.write_all(body).unwrap();
    assert!(rx.recv().unwrap().is_err());
    let mut rest = Vec::new();
    let _ = t.read_to_end(&mut rest);
}

#[test]
fn a_frame_that_carries_a_secret_is_not_sent_and_closes_the_session_when_received() {
    // Tests [@ANCHOR: ham_proxy_rf_session_send]
    // Tests [@ANCHOR: ham_proxy_rf_session_recv]
    let d = scratch("secret");
    let (acc, conn) = pair(
        &d,
        (Some(STATION), Some("W1GW")),
        (Some(STATION), Some("W1NODE")),
    );
    let (port, _rx) = serve(acc, "W1GW");
    let mut s = RfSession::connect(
        &conn,
        TcpStream::connect(("127.0.0.1", port)).unwrap(),
        "W1NODE",
    )
    .unwrap();
    assert!(s.send(&json!({"a": {"Password": "x"}})).is_err());
    assert!(s
        .send(&json!({"pem": "-----BEGIN PRIVATE KEY-----"}))
        .is_err());
    drop(s);
    // A peer that writes one anyway (raw frame after a good hello) is dropped by the receiver.
    let (acc, conn) = pair(
        &d,
        (Some(STATION), Some("W1GW")),
        (Some(STATION), Some("W1NODE")),
    );
    let (port, rx) = serve(acc, "W1GW");
    let mut cfg = conn.configure().unwrap();
    cfg.set_verify_hostname(false);
    cfg.set_use_server_name_indication(false);
    let mut t = cfg
        .connect("", TcpStream::connect(("127.0.0.1", port)).unwrap())
        .unwrap();
    for body in [
        &br#"{"hello":"hamlink-rf/1","callsign":"W1NODE"}"#[..],
        &br#"{"secret":"x"}"#[..],
    ] {
        t.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
        t.write_all(body).unwrap();
    }
    assert!(rx.recv().unwrap().is_err());
}

#[test]
fn an_encrypting_client_is_refused_in_the_handshake() {
    // Tests [@ANCHOR: ham_proxy_rf_session_accept]
    let d = scratch("enc");
    let ca = make_ca(&d.0);
    let s = make_leaf(&d.0, &ca, "srv", Some(STATION), Some("W1GW"));
    let c = make_leaf(&d.0, &ca, "cli", Some(STATION), Some("W1NODE"));
    let acc = ham_acceptor_mutual(&s.0, &s.1, &ca.0).unwrap();
    let (port, rx) = serve(acc, "W1GW");
    let mut b = SslConnector::builder(openssl::ssl::SslMethod::tls_client()).unwrap();
    b.set_ca_file(&ca.0).unwrap();
    b.set_certificate_file(&c.0, openssl::ssl::SslFiletype::PEM)
        .unwrap();
    b.set_private_key_file(&c.1, openssl::ssl::SslFiletype::PEM)
        .unwrap();
    // The default suites encrypt; the acceptor offers only integrity-only ones.
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut cfg = b.build().configure().unwrap();
    cfg.set_verify_hostname(false);
    cfg.set_use_server_name_indication(false);
    assert!(cfg.connect("", tcp).is_err());
    assert!(rx.recv().unwrap().is_err());
}
