//! Routes on their own, and one real exchange over loopback UDP.
#![allow(clippy::expect_used)]

#[path = "../../ham_quac/tests/common/testkit.rs"]
#[allow(dead_code)]
mod testkit;

use ham_quac::peer::{Client, Event};
use ham_quac::udp;
use ham_quac_web::{Response, Site};
use std::net::UdpSocket;
use std::time::Duration;

fn site() -> Site {
    Site::new()
        .get("/", |r| Response::text(format!("{} {}", r.caller, r.query)))
        .post("/set", |r| Response::text(r.body))
}

fn ask(request: &str) -> String {
    String::from_utf8(site().answer("K1ABC", request.as_bytes())).expect("utf-8")
}

// Tests [@ANCHOR: quac_web_answer]
#[test]
fn a_route_is_given_the_caller_query_and_body() {
    let r = ask("GET /?a=1 HTTP/1.1\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 200\r\ncontent-type: text/plain"));
    assert!(r.ends_with("\r\n\r\nK1ABC a=1"));
    assert!(ask("POST /set HTTP/1.1\r\n\r\n90").ends_with("\r\n\r\n90"));
}

// Tests [@ANCHOR: quac_web_answer]
#[test]
fn head_has_no_body_and_what_has_no_route_is_refused() {
    let r = ask("HEAD / HTTP/1.1\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 200") && r.ends_with("\r\n\r\n"));
    assert!(ask("GET /no HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
    assert!(ask("GET /set HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405"));
    assert!(ask("nonsense").starts_with("HTTP/1.1 400"));
}

// Tests [@ANCHOR: quac_web_serve]
// Tests [@ANCHOR: quac_web_attach]
// Tests [@ANCHOR: quac_udp_serve]
// Tests [@ANCHOR: quac_server_set_handler]
#[test]
fn a_client_gets_a_page_over_loopback_udp() {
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
    std::thread::spawn(move || site().serve(sid, server_trust, "w1xyz.ham", &socket));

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
