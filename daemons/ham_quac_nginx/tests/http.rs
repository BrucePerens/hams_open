//! What a QUAC request becomes, against a stand-in HTTP server on loopback.
#![allow(clippy::expect_used)]

use ham_quac_nginx::answer;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};

/// Answers one connection with `response`; returns what it was asked.
fn upstream(response: Vec<u8>) -> (SocketAddr, std::thread::JoinHandle<String>) {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind");
    let at = l.local_addr().expect("address");
    let asked = std::thread::spawn(move || {
        let (mut s, _) = l.accept().expect("accept");
        let mut buf = [0u8; 2048];
        let n = s.read(&mut buf).expect("request");
        let _ = s.write_all(&response);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    });
    (at, asked)
}

fn nowhere() -> SocketAddr {
    "127.0.0.1:1".parse().expect("address")
}

fn text(r: Vec<u8>) -> String {
    String::from_utf8(r).expect("utf-8")
}

// Tests [@ANCHOR: quac_nginx_answer]
// Tests [@ANCHOR: quac_nginx_fetch]
#[test]
fn a_get_is_asked_of_the_site_and_its_answer_relayed() {
    let (at, asked) = upstream(
        b"HTTP/1.1 301 Moved\r\nServer: x\r\nContent-Type: text/a\r\nLocation: /b\r\n\r\nbody"
            .to_vec(),
    );
    let r = answer(at, "w1xyz.ham", b"GET /a?q=1 HTTP/1.1\r\n\r\n");
    assert_eq!(
        text(r),
        "HTTP/1.1 301\r\ncontent-type: text/a\r\nlocation: /b\r\n\r\nbody"
    );
    assert_eq!(
        asked.join().expect("thread"),
        "GET /a?q=1 HTTP/1.0\r\nHost: w1xyz.ham\r\n\r\n"
    );
}

// Tests [@ANCHOR: quac_nginx_answer]
#[test]
fn only_a_well_formed_get_or_head_reaches_the_site() {
    let ask = |r: &[u8]| text(answer(nowhere(), "h", r));
    assert!(ask(b"POST / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405"));
    assert!(ask(b"GET /a\nX:y HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert!(ask(b"GET http://other/ HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert!(ask(b"nonsense").starts_with("HTTP/1.1 400"));
}

// Tests [@ANCHOR: quac_nginx_answer]
#[test]
fn a_site_that_is_down_or_says_too_much_is_a_502() {
    let get = b"GET / HTTP/1.1\r\n\r\n";
    assert!(text(answer(nowhere(), "h", get)).starts_with("HTTP/1.1 502"));
    let mut big = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    big.resize(ham_quac_nginx::MAX_ANSWER as usize + 1, b'a');
    let (at, _asked) = upstream(big);
    assert!(text(answer(at, "h", get)).starts_with("HTTP/1.1 502"));
}
