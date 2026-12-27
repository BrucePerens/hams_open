//! The UDP binding, over loopback only.
#![allow(clippy::expect_used)]

mod common;

use common::testkit;
use ham_quac::peer::{Client, Event, Server};
use ham_quac::udp;
use std::net::UdpSocket;
use std::time::Duration;

// Tests [@ANCHOR: quac_udp_serve]
// Tests [@ANCHOR: quac_server_set_handler]
#[test]
fn a_handler_is_told_the_caller_over_loopback_udp() {
    let pki = testkit::Pki::new();
    let now = udp::unix_now();
    let cid = pki.issue("K1ABC", 2, now - 1000, now + 1000, None);
    let sid = pki.issue("W1XYZ", 3, now - 1000, now + 1000, None);
    let socket = UdpSocket::bind("127.0.0.1:0").expect("bind");
    let at = socket.local_addr().expect("address");
    let mine = UdpSocket::bind("127.0.0.1:0").expect("bind");
    let mut client = Client::new(cid, pki.trust());
    let server_trust = pki.trust();
    // the thread ends with the test process
    std::thread::spawn(move || {
        let mut server = Server::new(sid, server_trust, &["w1xyz.ham"], now, |_| Vec::new());
        server.set_handler(|caller, _| format!("\r\n\r\n{caller} x").into_bytes());
        udp::serve(&mut server, &socket)
    });

    let (mut pending, packets) =
        client.open("w1xyz.ham", b"GET /?x HTTP/1.1\r\n\r\n", udp::unix_now());
    udp::transmit(&mine, at, &packets);
    mine.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    let mut conn = None;
    let mut buf = [0u8; 2048];
    for _ in 0..50 {
        let (n, from) = mine.recv_from(&mut buf).expect("an answer");
        match conn.as_mut() {
            None => {
                if let Event::Established(c) =
                    client.on_packet(&mut pending, &buf[..n], udp::unix_now())
                {
                    conn = Some(c);
                }
            }
            Some(c) => {
                let back = c.on_data(udp::id_of(from), &buf[..n]).expect("data");
                udp::transmit(&mine, at, &back);
            }
        }
        if let Some(page) = conn.as_ref().and_then(|c| c.response(0)) {
            assert!(page.ends_with(b"\r\n\r\nK1ABC x"));
            return;
        }
    }
    panic!("no page");
}
