#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Hostile peers at the gateway's two sockets: a ham side that sends truncated, oversized, ambiguous or smuggled requests (or sends
//! nothing at all), and a site that answers with nothing, with half a handshake or with far too much. Every case goes through the
//! real `serve_one_policed` over integrity-only TLS on loopback and must end in a clean error or a close within the idle timeout, must
//! contact the site only for a request it should forward, and must never let a client-written `X-Ham-*` header, a second `Host` or a
//! second body length reach the site.
//!
//! The crate is synchronous, so slow and silent peers are real sockets with the real one-second idle timeout rather than a paused
//! tokio clock. A peer that drips one byte per timeout is not bounded in total time on purpose: HF links are that slow.

use ham_proxy::policy::{Policy, Whitelist};
use ham_proxy::{
    ham_acceptor, ham_connector, serve_one_policed, set_idle_timeout, site_connector, ProxyError,
    GATEWAY,
};
use openssl::ssl::{SslAcceptor, SslMethod};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// One self-signed certificate (also the trust anchor of both legs) for `localhost`, made once per test binary.
fn cert() -> &'static (PathBuf, PathBuf) {
    static C: OnceLock<(PathBuf, PathBuf, tempfile::TempDir)> = OnceLock::new();
    let c = C.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        let (c, k) = (d.path().join("c.pem"), d.path().join("k.pem"));
        let ok = Command::new("openssl")
            .args([
                "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
            ])
            .args([
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=DNS:localhost",
            ])
            .arg("-keyout")
            .arg(&k)
            .arg("-out")
            .arg(&c)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok);
        (c, k, d)
    });
    // Both paths live as long as the process.
    static P: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    P.get_or_init(|| (c.0.clone(), c.1.clone()))
}

/// What the site does with the connection the gateway opens.
#[derive(Clone)]
enum Site {
    /// Reads the request, then sends these bytes and closes.
    Answer(Vec<u8>),
    /// Completes TLS and reads the request, then says nothing and keeps the connection open.
    Silent,
    /// Accepts the TCP connection and never starts TLS.
    NoHandshake,
}

struct Outcome {
    res: Result<(), ProxyError>,
    reply: Vec<u8>,
    /// What the site received (`Some` once the gateway connected), the request as the site's TLS endpoint decrypted it.
    site_saw: Option<Vec<u8>>,
    took: Duration,
}

/// Whether the ham client closes at once after writing, or stays connected and waits for the gateway to end the connection.
#[derive(Clone, Copy, PartialEq)]
enum Client {
    CloseAfterWrite,
    StayOpen,
}

fn whitelist(paths: &[&str]) -> Whitelist {
    let mut w = Whitelist::default();
    w.add_site(
        "localhost",
        paths.iter().map(|s| (*s).to_string()).collect(),
    );
    w
}

/// One connection through the gateway. `request` is built from the port the site listens on (it goes in the `Host` header).
fn flow(request: &dyn Fn(u16) -> Vec<u8>, client: Client, wl: Whitelist, site: Site) -> Outcome {
    set_idle_timeout(1);
    ham_proxy::resolve::allow_private_upstream(); // the site is on loopback
    let (c, k) = cert();
    let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls_server()).unwrap();
    b.set_certificate_chain_file(c).unwrap();
    b.set_private_key_file(k, openssl::ssl::SslFiletype::PEM)
        .unwrap();
    let site_acc = b.build();
    let sl = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = sl.local_addr().unwrap().port();
    let (done, saw) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
    let (d2, s2) = (done.clone(), saw.clone());
    let site_thread = thread::spawn(move || {
        let Ok((tcp, _)) = sl.accept() else { return };
        if d2.load(Ordering::SeqCst) {
            return; // the unblocking connection made after the case ended
        }
        let wait_for_end = || {
            for _ in 0..200 {
                if d2.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        };
        if matches!(site, Site::NoHandshake) {
            *s2.lock().unwrap() = Some(Vec::new());
            wait_for_end();
            return;
        }
        tcp.set_read_timeout(Some(Duration::from_millis(400))).ok();
        let Ok(mut t) = site_acc.accept(tcp) else {
            *s2.lock().unwrap() = Some(Vec::new());
            return;
        };
        let mut got = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = t.read(&mut buf) {
            if n == 0 || got.len() > 4 << 20 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        *s2.lock().unwrap() = Some(got);
        match site {
            Site::Answer(a) => {
                let _ = t.write_all(&a);
            }
            _ => wait_for_end(),
        }
    });
    let log = Arc::new(Mutex::new(Vec::new()));
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let policy = Policy::new(wl, "W1AW", Box::new(Sink(log))).unwrap();
    let acc = ham_acceptor(c, k).unwrap();
    let conn = site_connector(Some(c.as_path())).unwrap();
    let pl = TcpListener::bind("127.0.0.1:0").unwrap();
    let paddr = pl.local_addr().unwrap();
    let start = Instant::now();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (s, _) = pl.accept().unwrap();
        let r = serve_one_policed(s, &acc, &conn, GATEWAY, "", None, None, Some(&policy));
        let _ = tx.send(r);
    });
    let cli = ham_connector(c).unwrap();
    let tcp = TcpStream::connect(paddr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let mut reply = Vec::new();
    if let Ok(mut s) = cli.connect("localhost", tcp) {
        let _ = s.write_all(&request(port));
        if client == Client::StayOpen {
            let _ = s.read_to_end(&mut reply);
        }
    }
    let res = rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the gateway must end every connection, not hang");
    let took = start.elapsed();
    done.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(("127.0.0.1", port)); // unblock the site's accept
    site_thread.join().unwrap();
    let site_saw = saw.lock().unwrap().clone();
    Outcome {
        res,
        reply,
        site_saw,
        took,
    }
}

/// What a case must end in.
#[derive(Clone, Copy, PartialEq)]
enum Expect {
    /// An error, and the site never contacted.
    Refused,
    /// Served: the site got the request, rebuilt.
    Forwarded,
    /// Either of the above, but if forwarded the rebuilt request is clean.
    Either,
}

/// The request the site received, split into head lines and body; panics (a failed case) if the head is not clean.
fn check_forwarded(case: &str, up: &[u8]) -> (Vec<String>, Vec<u8>) {
    let at = up
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("{case}: no end of head in {up:?}"));
    let head = std::str::from_utf8(&up[..at])
        .unwrap_or_else(|_| panic!("{case}: head is not UTF-8: {:?}", &up[..at]));
    let body = up[at + 4..].to_vec();
    assert!(
        !head.replace("\r\n", "").contains(['\r', '\n']),
        "{case}: bare CR or LF in the head {head:?}"
    );
    let mut host = 0;
    let mut lens = 0;
    for l in head.split("\r\n").skip(1) {
        let (n, _) = l
            .split_once(':')
            .unwrap_or_else(|| panic!("{case}: header line without a colon: {l:?}"));
        assert!(
            n.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                || !n.to_ascii_lowercase().contains("x-ham"),
            "{case}: {l:?}"
        );
        let n = n.trim().to_ascii_lowercase();
        assert!(
            !n.starts_with("x-ham-"),
            "{case}: client X-Ham header reached the site: {l:?}"
        );
        assert!(
            !["transfer-encoding", "expect"].contains(&n.as_str()),
            "{case}: {l:?}"
        );
        host += usize::from(n == "host");
        lens += usize::from(n == "content-length");
    }
    assert_eq!(host, 1, "{case}: one Host: {head:?}");
    assert!(lens <= 1, "{case}: one Content-Length: {head:?}");
    (head.split("\r\n").map(str::to_string).collect(), body)
}

fn get(port: u16, extra: &str) -> Vec<u8> {
    format!("GET /ham/x HTTP/1.1\r\nHost: localhost:{port}\r\n{extra}\r\n").into_bytes()
}

fn post(port: u16, framing: &str, body: &[u8]) -> Vec<u8> {
    let mut v =
        format!("POST /ham/x HTTP/1.1\r\nHost: localhost:{port}\r\n{framing}\r\n").into_bytes();
    v.extend_from_slice(body);
    v
}

type Build = Box<dyn Fn(u16) -> Vec<u8> + Send + Sync>;

fn raw(s: &'static str) -> Build {
    Box::new(move |p| s.replace("{p}", &p.to_string()).into_bytes())
}

fn bytes(v: Vec<u8>) -> Build {
    Box::new(move |_| v.clone())
}

#[test]
fn malformed_requests_end_cleanly_and_nothing_unsafe_reaches_the_site() {
    // Tests [@ANCHOR: ham_proxy_serve_one_policed]
    // Tests [@ANCHOR: ham_proxy_read_head]
    // Tests [@ANCHOR: ham_proxy_body_read]
    // Tests [@ANCHOR: ham_proxy_unambiguous_head]
    // Tests [@ANCHOR: ham_proxy_request_target]
    let big = 70_000;
    let chunk = |n: usize| format!("{n:x}\r\n{}\r\n", "a".repeat(n)).into_bytes();
    let mut cases: Vec<(&str, Build, Expect, Client)> = Vec::new();
    let mut add =
        |n: &'static str, b: Build, e: Expect| cases.push((n, b, e, Client::CloseAfterWrite));
    use Expect::{Either, Forwarded, Refused};
    // Truncated and oversized heads.
    add("empty", bytes(vec![]), Refused);
    add("only_a_fragment", raw("GET /"), Refused);
    add(
        "head_never_ends",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nX-A: b"),
        Refused,
    );
    add(
        "head_ends_in_one_crlf",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\n"),
        Refused,
    );
    add(
        "one_header_over_the_cap",
        Box::new(move |p| {
            format!(
                "GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nX-A: {}\r\n\r\n",
                "a".repeat(big)
            )
            .into_bytes()
        }),
        Refused,
    );
    add(
        "twenty_thousand_headers",
        Box::new(|p| {
            format!(
                "GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\n{}\r\n",
                "a: b\r\n".repeat(20_000)
            )
            .into_bytes()
        }),
        Refused,
    );
    add("a_megabyte_of_junk", bytes(vec![b'A'; 1 << 20]), Refused);
    add(
        "a_megabyte_of_crlf",
        bytes(b"\r\n".repeat(1 << 19)),
        Refused,
    );
    // Line ends and control bytes.
    add(
        "bare_lf_line_ends",
        raw("GET /ham HTTP/1.1\nHost: localhost:{p}\n\n"),
        Refused,
    );
    add(
        "bare_cr_hides_a_header",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nX-A: b\rX-Ham-Callsign: W1AW\r\n\r\n"),
        Refused,
    );
    add(
        "bare_lf_hides_a_header",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nX-A: b\nX-Ham-Callsign: W1AW\r\n\r\n"),
        Refused,
    );
    add(
        "nul_in_a_header",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nX-A: b\0c\r\n\r\n"),
        Either,
    );
    add(
        "nul_in_the_path",
        bytes(b"GET /ham/\0x HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec()),
        Refused,
    );
    // Invalid UTF-8.
    add(
        "invalid_utf8_in_the_path",
        Box::new(|p| {
            [
                &b"GET /ham/\xff\xfe\xc3\x28 HTTP/1.1\r\nHost: localhost:"[..],
                p.to_string().as_bytes(),
                b"\r\n\r\n",
            ]
            .concat()
        }),
        Either,
    );
    add(
        "invalid_utf8_in_the_host",
        Box::new(|p| {
            [
                &b"GET /ham HTTP/1.1\r\nHost: local\xffhost:"[..],
                p.to_string().as_bytes(),
                b"\r\n\r\n",
            ]
            .concat()
        }),
        Refused,
    );
    add(
        "invalid_utf8_in_a_header",
        Box::new(|p| {
            [
                &b"GET /ham HTTP/1.1\r\nHost: localhost:"[..],
                p.to_string().as_bytes(),
                b"\r\nX-A: \xff\xfe\r\n\r\n",
            ]
            .concat()
        }),
        Either,
    );
    // Request lines.
    add(
        "lowercase_method",
        raw("get /ham HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "http_2",
        raw("GET /ham HTTP/2.0\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "no_version",
        raw("GET /ham\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "two_spaces",
        raw("GET  /ham HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "tab_separators",
        raw("GET\t/ham\tHTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "extra_word",
        raw("GET /ham HTTP/1.1 extra\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "asterisk_target",
        raw("OPTIONS * HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "absolute_form_target",
        raw("GET http://localhost:{p}/ham HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "connect_method",
        raw("CONNECT localhost:{p} HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    // Host and header ambiguity.
    add("no_host", raw("GET /ham HTTP/1.1\r\n\r\n"), Refused);
    add(
        "two_hosts",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nHost: evil.example\r\n\r\n"),
        Refused,
    );
    add(
        "host_with_space_before_colon",
        raw("GET /ham HTTP/1.1\r\nHost : localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "folded_header_hides_x_ham",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\n X-Ham-Callsign: W1AW\r\n\r\n"),
        Refused,
    );
    add(
        "tab_before_header_colon",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nX-Ham-Callsign\t: W1AW\r\n\r\n"),
        Refused,
    );
    add(
        "header_without_colon",
        raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\nnonsense\r\n\r\n"),
        Refused,
    );
    for host in [
        "localhost:{p}@evil.example",
        "evil.example",
        "evil.example:{p}",
        "localhost:{p}#evil",
        "localhost:{p}/x",
        "localhost:{p}\\x",
        "localhost:",
        "localhost:99999",
        "localhost:443x",
        "localhost:-1",
        "localhost:{p}:{p}",
        "[::1]:{p}",
        "127.0.0.1:{p}",
        "0x7f.1:{p}",
        "localhost%00.evil:{p}",
        "xn--e1afmkfd.example",
        "",
        " ",
        "..:{p}",
    ] {
        let line: &'static str =
            Box::leak(format!("GET /ham HTTP/1.1\r\nHost: {host}\r\n\r\n").into_boxed_str());
        add(line, raw(line), Refused);
    }
    add(
        "host_300_characters",
        Box::new(|_| {
            format!("GET /ham HTTP/1.1\r\nHost: {}\r\n\r\n", "a".repeat(300)).into_bytes()
        }),
        Refused,
    );
    add(
        "host_label_of_70k",
        Box::new(|_| {
            format!("GET /ham HTTP/1.1\r\nHost: {}\r\n\r\n", "a".repeat(60_000)).into_bytes()
        }),
        Refused,
    );
    add(
        "host_in_other_case_with_trailing_dot",
        raw("GET /ham HTTP/1.1\r\nHost: LocalHost.:{p}\r\n\r\n"),
        Either,
    );
    // Paths: the whitelist names /ham only.
    add(
        "path_outside_the_whitelist",
        raw("GET /other HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "path_climbs",
        raw("GET /ham/../other HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "path_climbs_escaped",
        raw("GET /ham/%2e%2e/other HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "path_climbs_with_backslash",
        raw("GET /ham\\..\\other HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "path_climbs_with_a_parameter",
        raw("GET /ham/..;x/other HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "path_prefix_without_boundary",
        raw("GET /hamster HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    add(
        "path_escaped_slash_prefix",
        raw("GET /ham%2fx HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Refused,
    );
    // Body framing.
    for (name, framing) in [
        (
            "cl_overflows_u64",
            "Content-Length: 18446744073709551616\r\n",
        ),
        ("cl_negative", "Content-Length: -1\r\n"),
        ("cl_hex", "Content-Length: 0x5\r\n"),
        ("cl_signed", "Content-Length: +5\r\n"),
        ("cl_empty", "Content-Length: \r\n"),
        ("cl_twice", "Content-Length: 5\r\nContent-Length: 5\r\n"),
        (
            "cl_and_te",
            "Content-Length: 5\r\nTransfer-Encoding: chunked\r\n",
        ),
        (
            "te_twice",
            "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n",
        ),
        ("te_list", "Transfer-Encoding: gzip, chunked\r\n"),
        ("te_unknown", "Transfer-Encoding: identity\r\n"),
        ("cl_over_the_cap", "Content-Length: 1048577\r\n"),
        ("cl_huge", "Content-Length: 99999999999\r\n"),
    ] {
        let f: &'static str = framing;
        add(name, Box::new(move |p| post(p, f, b"hello")), Refused);
    }
    add(
        "cl_longer_than_the_body_then_close",
        Box::new(|p| post(p, "Content-Length: 10\r\n", b"abc")),
        Refused,
    );
    add(
        "expect_continue_then_nothing",
        Box::new(|p| post(p, "Content-Length: 5\r\nExpect: 100-continue\r\n", b"")),
        Refused,
    );
    add(
        "chunk_size_not_hex",
        Box::new(|p| {
            post(
                p,
                "Transfer-Encoding: chunked\r\n",
                b"zz\r\nhello\r\n0\r\n\r\n",
            )
        }),
        Refused,
    );
    add(
        "chunk_size_overflows",
        Box::new(|p| {
            post(
                p,
                "Transfer-Encoding: chunked\r\n",
                b"ffffffffffffffffff\r\nhello\r\n0\r\n\r\n",
            )
        }),
        Refused,
    );
    add(
        "chunk_size_lies",
        Box::new(|p| {
            post(
                p,
                "Transfer-Encoding: chunked\r\n",
                b"ffff\r\nhello\r\n0\r\n\r\n",
            )
        }),
        Refused,
    );
    add(
        "chunks_never_end",
        Box::new(|p| post(p, "Transfer-Encoding: chunked\r\n", b"5\r\nhello\r\n")),
        Refused,
    );
    add(
        "chunked_body_over_the_cap",
        Box::new(move |p| {
            let mut b = Vec::new();
            for _ in 0..17 {
                b.extend(chunk(65536));
            }
            b.extend_from_slice(b"0\r\n\r\n");
            post(p, "Transfer-Encoding: chunked\r\n", &b)
        }),
        Refused,
    );
    add(
        "body_far_over_the_cap",
        Box::new(|p| post(p, "Content-Length: 1048576\r\n", &vec![b'x'; 8 << 20])),
        Either,
    );
    // Requests that are fine to forward, with everything a client might smuggle along.
    add("plain_get", Box::new(|p| get(p, "")), Forwarded);
    add(
        "client_x_ham_headers",
        Box::new(|p| {
            get(p, "X-Ham-Callsign: W1AW\r\nx-ham-session: abc\r\nX-HAM-MAC: 00\r\nX-Ham-Body-Sha256: 00\r\n")
        }),
        Forwarded,
    );
    add(
        "pipelined_second_request",
        Box::new(|p| {
            let mut v = get(p, "");
            v.extend_from_slice(b"GET /secret HTTP/1.1\r\nHost: x\r\n\r\n");
            v
        }),
        Forwarded,
    );
    add(
        "escaped_crlf_in_the_path",
        raw("GET /ham/%0d%0aX-Ham-Callsign:%20W1AW HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n"),
        Forwarded,
    );
    add(
        "accept_encoding_with_space",
        Box::new(|p| get(p, "Accept-Encoding : gzip\r\n")),
        Refused,
    );
    add(
        "accept_encoding_gzip",
        Box::new(|p| get(p, "Accept-Encoding: gzip, br\r\n")),
        Forwarded,
    );
    add(
        "body_with_trailing_bytes",
        Box::new(|p| post(p, "Content-Length: 5\r\n", b"helloEXTRA")),
        Forwarded,
    );
    add(
        "chunked_body",
        Box::new(|p| {
            post(
                p,
                "Transfer-Encoding: chunked\r\n",
                b"5\r\nhello\r\n0\r\n\r\n",
            )
        }),
        Forwarded,
    );
    add(
        "chunk_extension_and_trailer",
        Box::new(|p| {
            post(
                p,
                "Transfer-Encoding: chunked\r\n",
                b"5;a=b\r\nhello\r\n0\r\nX-Ham-Callsign: W1AW\r\n\r\n",
            )
        }),
        Forwarded,
    );
    add(
        "expect_continue_with_body",
        Box::new(|p| post(p, "Content-Length: 5\r\nExpect: 100-continue\r\n", b"hello")),
        Either,
    );
    add(
        "client_te_and_cl_zero_body",
        Box::new(|p| post(p, "Content-Length: 0\r\n", b"")),
        Forwarded,
    );

    let must_not: &[(&str, &[&str])] = &[
        ("pipelined_second_request", &["secret"]),
        ("body_with_trailing_bytes", &["EXTRA"]),
        ("chunk_extension_and_trailer", &["W1AW", "a=b"]),
        ("accept_encoding_gzip", &["gzip", "br"]),
    ];
    let must: &[(&str, &[&str])] = &[
        ("plain_get", &["Accept-Encoding: identity"]),
        (
            "body_with_trailing_bytes",
            &["Content-Length: 5\r\n\r\nhello"],
        ),
        ("chunked_body", &["Content-Length: 5\r\n\r\nhello"]),
        (
            "chunk_extension_and_trailer",
            &["Content-Length: 5\r\n\r\nhello"],
        ),
    ];
    let site = Site::Answer(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec());
    for group in cases.chunks(6) {
        thread::scope(|sc| {
            for (name, build, expect, client) in group {
                let site = site.clone();
                sc.spawn(move || {
                    let client = if *expect == Expect::Refused {
                        *client
                    } else {
                        Client::StayOpen
                    };
                    let o = flow(build.as_ref(), client, whitelist(&["/ham"]), site);
                    assert!(
                        o.took < Duration::from_secs(10),
                        "{name}: took {:?}",
                        o.took
                    );
                    match (expect, &o.site_saw, &o.res) {
                        (Expect::Refused, saw, res) => {
                            assert!(saw.is_none(), "{name}: the site was contacted: {saw:?}");
                            assert!(
                                res.is_err(),
                                "{name}: should be an error, got Ok; reply {:?}",
                                String::from_utf8_lossy(&o.reply)
                            );
                        }
                        (Expect::Forwarded, Some(up), Ok(()))
                        | (Expect::Either, Some(up), Ok(())) => {
                            let (_, _) = check_forwarded(name, up);
                            let text = String::from_utf8_lossy(up);
                            for (n, bad) in must_not {
                                if n == name {
                                    for b in *bad {
                                        assert!(
                                            !text.contains(b),
                                            "{name}: site saw {b:?} in {text:?}"
                                        );
                                    }
                                }
                            }
                            for (n, want) in must {
                                if n == name {
                                    for w in *want {
                                        assert!(
                                            text.contains(w),
                                            "{name}: site did not see {w:?} in {text:?}"
                                        );
                                    }
                                }
                            }
                        }
                        (Expect::Either, None, _) | (Expect::Either, Some(_), Err(_)) => {}
                        (e, saw, res) => panic!(
                            "{name}: expected {}, got site_saw={saw:?} res={res:?}",
                            if *e == Expect::Forwarded {
                                "forwarded"
                            } else {
                                "other"
                            }
                        ),
                    }
                });
            }
        });
    }
}

#[test]
fn a_whitelisted_site_with_no_path_list_is_still_not_open_to_other_hosts_or_ports() {
    // Tests [@ANCHOR: ham_proxy_serve_one_policed]
    let mut w = Whitelist::default();
    w.add_site("localhost", vec![]);
    let o = flow(
        &|_| b"GET / HTTP/1.1\r\nHost: localhost.evil.example:443\r\n\r\n".to_vec(),
        Client::StayOpen,
        w,
        Site::Silent,
    );
    assert!(o.res.is_err() && o.site_saw.is_none());
}

#[test]
fn silent_and_stalling_ham_clients_are_dropped_within_the_idle_timeout() {
    // Tests [@ANCHOR: ham_proxy_set_idle_timeout]
    // Tests [@ANCHOR: ham_proxy_limit_idle]
    let hold: &[(&str, Build)] = &[
        ("nothing_after_the_handshake", bytes(vec![])),
        ("half_a_request_line", raw("GET /ha")),
        (
            "head_without_its_end",
            raw("GET /ham HTTP/1.1\r\nHost: localhost:{p}\r\n"),
        ),
        (
            "body_shorter_than_declared",
            Box::new(|p| post(p, "Content-Length: 10\r\n", b"abc")),
        ),
        (
            "chunked_body_unfinished",
            Box::new(|p| post(p, "Transfer-Encoding: chunked\r\n", b"5\r\nhel")),
        ),
        (
            "expect_continue_never_followed",
            Box::new(|p| post(p, "Content-Length: 5\r\nExpect: 100-continue\r\n", b"")),
        ),
    ];
    thread::scope(|sc| {
        for (name, build) in hold {
            sc.spawn(move || {
                let o = flow(
                    build.as_ref(),
                    Client::StayOpen,
                    whitelist(&["/ham"]),
                    Site::Silent,
                );
                assert!(o.res.is_err(), "{name}");
                assert!(o.site_saw.is_none(), "{name}: the site was contacted");
                assert!(
                    o.took >= Duration::from_millis(500),
                    "{name}: ended before the idle timeout, {:?}",
                    o.took
                );
                assert!(o.took < Duration::from_secs(8), "{name}: took {:?}", o.took);
            });
        }
    });
}

#[test]
fn a_site_that_stalls_or_never_speaks_tls_ends_the_flow_with_an_error() {
    // Tests [@ANCHOR: ham_proxy_connect_upstream]
    // Tests [@ANCHOR: ham_proxy_relay_response]
    for (name, site) in [
        ("silent_after_the_request", Site::Silent),
        ("no_tls_handshake", Site::NoHandshake),
    ] {
        let o = flow(
            &|p| get(p, ""),
            Client::StayOpen,
            whitelist(&["/ham"]),
            site,
        );
        assert!(o.res.is_err(), "{name}: {:?}", o.res);
        assert!(o.took < Duration::from_secs(8), "{name}: took {:?}", o.took);
    }
    // A reply that stops in the middle of its head: whatever arrived is passed on and the flow ends.
    let o = flow(
        &|p| get(p, ""),
        Client::StayOpen,
        whitelist(&["/ham"]),
        Site::Answer(b"HTTP/1.1 200 OK\r\nContent-Ty".to_vec()),
    );
    assert!(o.took < Duration::from_secs(8));
}

#[test]
fn oversized_site_replies_are_bounded_or_streamed_not_buffered_without_limit() {
    // Tests [@ANCHOR: ham_proxy_relay_response]
    // A page past the 8 MiB cap is replaced by a small block page.
    let mut html =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><body>"
            .to_vec();
    html.extend(std::iter::repeat_n(b'a', 9 << 20));
    let o = flow(
        &|p| get(p, ""),
        Client::StayOpen,
        whitelist(&["/ham"]),
        Site::Answer(html),
    );
    assert!(o.reply.len() < 8192, "reply of {} bytes", o.reply.len());
    assert!(String::from_utf8_lossy(&o.reply).starts_with("HTTP/1.1 502"));
    // A large non-HTML reply is streamed on, byte for byte, still bounded by the site closing.
    let mut big =
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
            .to_vec();
    big.extend(std::iter::repeat_n(b'x', 300_000));
    let o = flow(
        &|p| get(p, ""),
        Client::StayOpen,
        whitelist(&["/ham"]),
        Site::Answer(big.clone()),
    );
    assert!(o.res.is_ok());
    assert!(o.reply == big, "{} of {} bytes", o.reply.len(), big.len());
    // A chunked page with a lying chunk size, and an HTML page claiming a gzip body: refused with the block page.
    for head in [
        "Transfer-Encoding: chunked\r\n",
        "Content-Encoding: gzip\r\n",
    ] {
        let page = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{head}\r\nffffffff\r\nnot chunks"
        )
        .into_bytes();
        let o = flow(
            &|p| get(p, ""),
            Client::StayOpen,
            whitelist(&["/ham"]),
            Site::Answer(page),
        );
        assert!(
            String::from_utf8_lossy(&o.reply).starts_with("HTTP/1.1 502"),
            "{head}"
        );
    }
}
