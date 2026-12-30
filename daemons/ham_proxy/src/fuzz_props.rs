//! Property tests for every parser of untrusted bytes in the proxy: random, truncated and bit-flipped input must never panic and
//! never grow past what the input justifies. Run in release (`cargo test --release`); the seeded corpora in `tests/fuzz_*.rs` cover
//! the same entry points with hand-picked hostile shapes, these add shrinking and fresh inputs on every run.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use crate::body::{matches_mac, read_body, read_request, with_body, MAX_BODY};
use crate::dane::authenticated_tlsa;
use crate::indicator::{dechunk, has_unhandled_password, header, inject};
use crate::lan::{parse_target, upstream_head};
use crate::login::answer_from_reply;
use crate::resolve::parse_aaaa;
use crate::session::Sessions;
use crate::session_head;
use proptest::prelude::*;
use std::io::{Read, Write};

/// `data` cut and with one bit flipped (both taken modulo the length).
fn mangle(data: &[u8], cut: usize, flip: usize) -> Vec<u8> {
    let mut v = data[..cut % (data.len() + 1)].to_vec();
    if !v.is_empty() {
        let i = flip % (v.len() * 8);
        v[i / 8] ^= 1 << (i % 8);
    }
    v
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

// [@ANCHOR: ham_proxy_struct_slow_stream]
/// A stream that hands out `data` in reads of at most `step` bytes, then end of file, and records what is written.
struct Slow {
    data: Vec<u8>,
    at: usize,
    step: usize,
    out: Vec<u8>,
}
impl Slow {
    fn new(data: &[u8], step: usize) -> Self {
        Slow {
            data: data.to_vec(),
            at: 0,
            step: step.max(1),
            out: Vec::new(),
        }
    }
}
impl Read for Slow {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = b.len().min(self.step).min(self.data.len() - self.at);
        b[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
impl Write for Slow {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.out.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const REQ: &[u8] = b"POST /a?b=1 HTTP/1.1\r\nHost: x.example\r\nContent-Length: 11\r\nX-Ham-Session: s\r\n\r\nhello world";
const CHUNKED: &[u8] = b"POST /a HTTP/1.1\r\nHost: x.example\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n5\r\nhello\r\n6;x=y\r\n world\r\n0\r\n\r\n";
const AAAA: &[u8] = &[
    0, 7, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0, 1, b'a', 0, 0, 28, 0, 1, 0xC0, 12, 0, 28, 0, 1, 0, 0,
    0, 60, 0, 16, 0x20, 0x01, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    #[test]
    fn request_heads_and_bodies(
        raw in proptest::collection::vec(any::<u8>(), 0..3000), step in 1usize..5000,
        cut in any::<usize>(), flip in any::<usize>()
    ) {
        for input in [raw.clone(), mangle(REQ, cut, flip), mangle(CHUNKED, cut, flip)] {
            let mut s = Slow::new(&input, step);
            if let Ok((head, rest)) = read_request(&mut s) {
                prop_assert!(head.ends_with(b"\r\n\r\n"));
                prop_assert!(head.len() + rest.len() <= input.len());
                let h = text(&head);
                prop_assert!(!h.replace("\r\n", "").contains(['\r', '\n']));
                if let Ok(Some(b)) = read_body(&mut s, &h, rest) {
                    prop_assert!(b.len() <= MAX_BODY);
                    prop_assert!(s.out.len() <= 25);
                }
            }
        }
    }

    #[test]
    fn body_lengths_that_lie(len in "[0-9a-z+ -]{0,8}", body in proptest::collection::vec(any::<u8>(), 0..2000), step in 1usize..3000) {
        let head = format!("POST / HTTP/1.1\r\nContent-Length: {len}\r\n\r\n");
        let mut s = Slow::new(&body, step);
        if let Ok(Some(b)) = read_body(&mut s, &head, Vec::new()) {
            prop_assert!(b.len() <= body.len());
            prop_assert_eq!(len.trim().parse::<usize>().ok(), Some(b.len()));
        }
    }

    #[test]
    fn chunks(b in proptest::collection::vec(any::<u8>(), 0..800), cut in any::<usize>(), flip in any::<usize>()) {
        if let Some(out) = dechunk(&b) {
            prop_assert!(out.len() <= b.len());
        }
        let good = b"5\r\nhello\r\n6;x=y\r\n world\r\n0\r\n\r\n";
        if let Some(out) = dechunk(&mangle(good, cut, flip)) {
            prop_assert!(out.len() <= good.len());
        }
    }

    #[test]
    fn rewriting_a_head(head in any::<Vec<u8>>(), body in proptest::option::of(any::<Vec<u8>>())) {
        let out = with_body(&head, body.as_deref());
        prop_assert!(out.ends_with(body.as_deref().unwrap_or(&[])));
        let t = text(&head);
        let _ = matches_mac(&t, body.as_deref());
        let _ = header(&t, "host");
        let kept = session_head(&t, Some("W1AW"));
        prop_assert!(kept.len() <= t.len() + 40);
    }

    #[test]
    fn browser_targets(head in any::<String>(), host in "[a-z0-9.:-]{0,40}", path in "[ -~]{0,40}") {
        for h in [head, format!("GET http://{host}/{path} HTTP/1.1\r\n\r\n"), format!("CONNECT {host} HTTP/1.1\r\n\r\n"),
                  format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n")] {
            if let Some(t) = parse_target(&h) {
                prop_assert!(!t.host.is_empty() && t.host.len() < 254);
                prop_assert!(t.host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-'));
                let _ = upstream_head(&h, &t, &t.path);
            }
        }
    }

    #[test]
    fn dns_and_login_answers(p in proptest::collection::vec(any::<u8>(), 0..400), q in proptest::collection::vec(any::<u8>(), 0..40),
                             cut in any::<usize>(), flip in any::<usize>(), reply in any::<String>()) {
        prop_assert!(parse_aaaa(&p).len() <= p.len() / 16 + 1);
        prop_assert!(parse_aaaa(&mangle(AAAA, cut, flip)).len() <= 1);
        let _ = authenticated_tlsa(&q, &p);
        let _ = answer_from_reply(&reply);
        let _ = answer_from_reply(&format!("HTTP/1.1 200 OK\r\n\r\n{reply}"));
    }

    #[test]
    fn html_pages(html in any::<Vec<u8>>(), cut in any::<usize>(), flip in any::<usize>()) {
        let page = b"<html><body class=\"a>b\"><form><input type=pass&#119;ord name=p><INPUT TYPE='password' x></form></body>";
        for h in [html, mangle(page, cut, flip)] {
            let out = inject(&h);
            prop_assert!(out.len() >= h.len());
            let _ = has_unhandled_password(&h);
        }
    }

    #[test]
    fn session_proofs(head in any::<String>(), sid in "[0-9a-f]{0,32}", ts in any::<String>(), nonce in any::<String>(), mac in any::<String>()) {
        let s = Sessions::default();
        let _ = s.check(&head, 1000);
        let h = format!("GET / HTTP/1.1\r\nHost: a\r\nX-Ham-Session: {sid}\r\nX-Ham-Ts: {ts}\r\nX-Ham-Nonce: {nonce}\r\nX-Ham-Mac: {mac}\r\n\r\n");
        prop_assert!(s.check(&h, 1000).map_or(true, |who| who.is_none()));
    }
}
