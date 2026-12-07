#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Structured malformed input for every ham_proxy parser that takes bytes from the network and needs no socket: chunked bodies, HTML
//! scanning, request heads, the login reply from hams.com, DNS answers, the signed whitelist, the session proof and the callsign rule.
//! Each case must end in a value or a clean error: no panic, no hang, no output larger than the input allows, and nothing a client
//! wrote reaches the site as a trusted `X-Ham-*` header. The generator is a seeded xorshift, so a failure replays exactly.
//!
//! The crate is synchronous (std sockets and OpenSSL), so there is no tokio clock to pause: slow and silent peers are in
//! `fuzz_peers.rs` with the real one-second idle timeout.

use ham_proxy::dane::{authenticated_tlsa, parse_tlsa, tlsa_query};
use ham_proxy::indicator::{dechunk, has_unhandled_password, inject, verify_header};
use ham_proxy::lan::{parse_target, upstream_head};
use ham_proxy::login::{answer_from_reply, HttpAnswer};
use ham_proxy::resolve::{aaaa_query, address_allowed, parse_aaaa};
use ham_proxy::session::Sessions;
use ham_proxy::signed_list::verify_list;
use ham_proxy::{session_head, transform_html, ProxyError};
use openssl::pkey::PKey;
use std::net::{IpAddr, Ipv6Addr};

/// Seeded xorshift64*: the whole corpus is reproducible from the seed in the failure message.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

/// Bytes that break parsers: line ends, separators, NUL, high bytes, quotes, escapes.
const NASTY: [u8; 16] = [
    0, b'\r', b'\n', b' ', b'\t', b':', b';', b'%', b'&', b'#', b'"', b'\'', b'<', b'>', 0x80, 0xff,
];

/// A mutated copy of `seed` (or of a splice with `other`): flips, inserts, deletions, duplicated ranges, truncation, long runs.
fn mutate(r: &mut Rng, seed: &[u8], other: &[u8]) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..1 + r.below(6) {
        match r.below(8) {
            0 if !v.is_empty() => {
                let i = r.below(v.len());
                v[i] ^= 1 << r.below(8);
            }
            1 => {
                let i = r.below(v.len() + 1);
                v.insert(i, *r.pick(&NASTY));
            }
            2 if !v.is_empty() => {
                let a = r.below(v.len());
                let b = (a + 1 + r.below(8)).min(v.len());
                v.drain(a..b);
            }
            3 if !v.is_empty() => {
                let a = r.below(v.len());
                let b = (a + 1 + r.below(16)).min(v.len());
                let dup = v[a..b].to_vec();
                for _ in 0..1 + r.below(40) {
                    v.splice(a..a, dup.clone());
                }
            }
            4 => v.truncate(r.below(v.len() + 1)),
            5 if !other.is_empty() => {
                let i = r.below(v.len() + 1);
                let a = r.below(other.len());
                let b = (a + 1 + r.below(24)).min(other.len());
                v.splice(i..i, other[a..b].iter().copied());
            }
            6 => {
                let i = r.below(v.len() + 1);
                let run = vec![*r.pick(b"9fA<[\r0"); 1 + r.below(300)];
                v.splice(i..i, run);
            }
            _ => v.push(r.below(256) as u8),
        }
    }
    v
}

const ROUNDS: usize = 4000;

const CHUNK_SEEDS: [&[u8]; 4] = [
    b"5\r\nhello\r\n0\r\n\r\n",
    b"3;ext=1\r\nabc\r\n4\r\nwxyz\r\n0\r\nTrailer: x\r\n\r\n",
    b"0\r\n\r\n",
    b"ff\r\n",
];

#[test]
fn chunked_decoding_is_total_and_never_grows_the_input() {
    // Tests [@ANCHOR: ham_proxy_dechunk]
    let mut r = Rng(0xC0FFEE);
    for i in 0..ROUNDS * 4 {
        let seed = *r.pick(&CHUNK_SEEDS);
        let other = *r.pick(&CHUNK_SEEDS);
        let input = mutate(&mut r, seed, other);
        if let Some(out) = dechunk(&input) {
            assert!(out.len() <= input.len(), "case {i}: {input:?}");
        }
    }
    // Sizes that overflow, wrap or lie: all refused, none panics or allocates the size they claim.
    for size in [
        "ffffffffffffffff",
        "10000000000000000",
        "7fffffffffffffff",
        "8000000000000000",
        "fffffffffffffffe",
        "-1",
        "+5",
        "",
        "0x5",
        "5 ",
        "\u{ff10}",
    ] {
        let body = format!("{size}\r\nabc\r\n0\r\n\r\n");
        if let Some(out) = dechunk(body.as_bytes()) {
            assert!(out.len() <= 3, "{size:?}");
        }
    }
    // A million tiny chunks and a very long chunk-extension line.
    let many = b"1\r\na\r\n".repeat(200_000);
    assert!(dechunk(&many).is_none());
    let ext = format!("5;{}\r\nhello\r\n0\r\n\r\n", "x=y;".repeat(100_000));
    assert_eq!(dechunk(ext.as_bytes()).unwrap(), b"hello");
}

const HTML_SEEDS: [&[u8]; 6] = [
    b"<html><body><form><input type=password name=p></form></body></html>",
    b"<BODY onload=x><INPUT TYPE='PassWord' data-ham-login></BODY>",
    b"<input\ttype =\n\"pass&#119;ord\">",
    b"<input type=text><input/type=password>",
    b"<body class='a>b'><div id=ham-integrity-banner></div>",
    b"plain text with no tags at all",
];

#[test]
fn html_scanning_survives_hostile_pages_and_never_lets_a_password_through() {
    // Tests [@ANCHOR: ham_proxy_inject]
    // Tests [@ANCHOR: ham_proxy_has_unhandled_password]
    // Tests [@ANCHOR: ham_proxy_decode_refs]
    // Tests [@ANCHOR: ham_proxy_parse_attrs]
    // Tests [@ANCHOR: ham_proxy_find_ci]
    // Tests [@ANCHOR: ham_proxy_transform_html]
    let mut r = Rng(0xBADC0DE);
    for i in 0..ROUNDS {
        let seed = *r.pick(&HTML_SEEDS);
        let other = *r.pick(&HTML_SEEDS);
        let page = mutate(&mut r, seed, other);
        let injected = inject(&page);
        assert!(injected.len() >= page.len(), "case {i}");
        let blocked = has_unhandled_password(&page);
        let out = transform_html(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html",
            &page,
            "site.example",
            None,
            1,
        );
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.1 "), "case {i}");
        let (head, body) = text.split_once("\r\n\r\n").expect("a response head");
        let len: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .expect("a length")
            .parse()
            .unwrap();
        assert_eq!(len, out.len() - head.len() - 4, "case {i}");
        if blocked {
            assert!(text.starts_with("HTTP/1.1 403"), "case {i}: {page:?}");
            assert!(!body.contains("<input"), "a blocked page is never relayed");
        } else {
            assert!(
                body.to_ascii_lowercase().contains("ham-integrity-banner"),
                "case {i}: {page:?}"
            );
        }
    }
    // Pathological shapes at 1 MiB: unclosed tags and quotes, endless entities, nesting.
    let mib = 1 << 20;
    for page in [
        b"<input ".repeat(mib / 7),
        b"<input a='".repeat(mib / 10),
        b"<input a=\"&#".repeat(mib / 12),
        b"<<<<<<<<".repeat(mib / 8),
        [b"<input type=".to_vec(), vec![b'a'; mib]].concat(),
        format!("<input x=\"{}\">", "&#x0;".repeat(mib / 5)).into_bytes(),
        b"&#99999999999999999999999;".repeat(mib / 26),
    ] {
        let _ = has_unhandled_password(&page);
        let _ = inject(&page);
    }
}

#[test]
fn transform_html_refuses_hostile_response_framing() {
    // Tests [@ANCHOR: ham_proxy_transform_html]
    let page = b"<body>hi</body>";
    for head in [
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked",
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip",
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: ",
        "",
        "garbage",
        "HTTP/1.1",
        "\r\n\r\n",
    ] {
        let out = transform_html(head, page, "h", None, 1);
        assert!(out.starts_with(b"HTTP/1.1 "), "{head:?}");
    }
}

#[test]
fn integrity_headers_from_the_wire_are_total() {
    // Tests [@ANCHOR: ham_proxy_verify_header]
    // Tests [@ANCHOR: ham_proxy_unhex]
    let k = PKey::generate_ed25519().unwrap();
    let public = PKey::public_key_from_der(&k.public_key_to_der().unwrap()).unwrap();
    let good = ham_proxy::indicator::sign_header(&k, "h", 100, b"body").unwrap();
    let mut r = Rng(0x5EED);
    for i in 0..ROUNDS * 2 {
        let v = mutate(
            &mut r,
            good.as_bytes(),
            b"; ts=18446744073709551615; sig=zz; host=",
        );
        let v = String::from_utf8_lossy(&v).to_string();
        if verify_header(&v, &public, "h", b"body", 100, 60).is_ok() {
            assert_eq!(
                v.to_ascii_lowercase(),
                good,
                "case {i}: only the signed value verifies"
            );
        }
    }
    let _ = verify_header(&good, &public, "h", b"body", 0, 0);
}

/// A request head built from lines, with client-supplied `X-Ham-*` headers in every spelling a lenient parser might accept.
fn hostile_head(r: &mut Rng) -> String {
    let names = [
        "X-Ham-Callsign",
        "x-ham-callsign",
        "X-HAM-SESSION",
        " X-Ham-Callsign",
        "\tX-Ham-Callsign",
        "X-Ham-Callsign ",
        "X-Ham-",
        "x-ham-body-sha256",
        "Accept",
        "Cookie",
        "Host",
        "host ",
        "Content-Length",
        "Transfer-Encoding",
        "Expect",
        "Proxy-Connection",
        "Connection",
        "Accept-Encoding",
        "Accept-Encoding ",
        "X-Hamster",
    ];
    let values = [
        "W1AW",
        "a",
        "",
        "  spaced  ",
        "x\u{e9}y",
        "1, 2",
        "chunked",
        "100-continue",
        "12",
    ];
    let mut h = String::from(*r.pick(&[
        "GET /a HTTP/1.1",
        "POST /b?q=1 HTTP/1.1",
        "GET http://example.org/c HTTP/1.1",
        "CONNECT example.org:443 HTTP/1.1",
        "get / http/1.0",
        "GET /d",
    ]));
    h.push_str("\r\nHost: example.org\r\n");
    for _ in 0..r.below(8) {
        let sep = *r.pick(&[": ", ":", " : ", ":\t"]);
        h.push_str(&format!("{}{sep}{}\r\n", r.pick(&names), r.pick(&values)));
    }
    h.push_str("\r\n");
    h
}

/// Header names (trimmed, lower case) of the lines of a head after the request line.
fn header_names(head: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(head)
        .split("\r\n")
        .skip(1)
        .filter_map(|l| {
            l.split_once(':')
                .map(|(n, _)| n.trim().to_ascii_lowercase())
        })
        .collect()
}

#[test]
fn no_x_ham_header_a_client_wrote_reaches_the_site() {
    // Tests [@ANCHOR: ham_proxy_session_head]
    // Tests [@ANCHOR: ham_proxy_request_identity]
    // Tests [@ANCHOR: ham_proxy_body_with_body]
    let mut r = Rng(0x1234_5678);
    for i in 0..ROUNDS * 2 {
        let head = hostile_head(&mut r);
        // What the gateway and non-gateway paths send: the verified callsign is the only X-Ham header.
        let anon = session_head(&head, None);
        assert!(
            header_names(&anon).iter().all(|n| !n.starts_with("x-ham-")),
            "case {i}: {head:?}"
        );
        let with = session_head(&head, Some("W1AW"));
        let named: Vec<_> = header_names(&with)
            .into_iter()
            .filter(|n| n.starts_with("x-ham-"))
            .collect();
        assert_eq!(named, ["x-ham-callsign"], "case {i}: {head:?}");
        // The LAN path rebuilds the head from a parsed target.
        if let Some(t) = parse_target(&head) {
            let up = upstream_head(&head, &t, &t.path);
            assert!(
                header_names(&up).iter().all(|n| !n.starts_with("x-ham-")),
                "case {i}: {head:?}"
            );
            let hosts = header_names(&up).iter().filter(|n| *n == "host").count();
            assert_eq!(
                hosts, 1,
                "case {i}: exactly one Host goes upstream: {head:?}"
            );
        }
    }
}

#[test]
fn lan_targets_are_plain_dns_names_and_clean_paths() {
    // Tests [@ANCHOR: ham_proxy_lan_parse_target]
    // Tests [@ANCHOR: ham_proxy_lan_upstream_head]
    let seeds: [&[u8]; 6] = [
        b"GET http://example.org/a HTTP/1.1\r\nHost: example.org\r\n\r\n",
        b"CONNECT example.org:443 HTTP/1.1\r\n\r\n",
        b"GET /p HTTP/1.1\r\nHost: Example.ORG.:80\r\n\r\n",
        b"GET http://user@evil.example/ HTTP/1.1\r\n\r\n",
        b"POST http://a.ham:8080/x?y=1 HTTP/1.1\r\n\r\n",
        b"GET http://[::1]/ HTTP/1.1\r\n\r\n",
    ];
    let mut r = Rng(0xFEED);
    for i in 0..ROUNDS * 4 {
        let seed = *r.pick(&seeds);
        let other = *r.pick(&seeds);
        let head = String::from_utf8_lossy(&mutate(&mut r, seed, other)).to_string();
        // read_request refuses a bare CR or LF before any head reaches parse_target.
        if head.replace("\r\n", "").contains(['\r', '\n']) {
            continue;
        }
        if let Some(t) = parse_target(&head) {
            assert!(
                !t.host.is_empty()
                    && t.host.len() < 254
                    && t.host.bytes().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == b'.'
                        || c == b'-'),
                "case {i}: host {:?} from {head:?}",
                t.host
            );
            if t.connect {
                assert!(t.path.is_empty());
            } else {
                assert!(
                    t.path.starts_with('/') && !t.path.contains([' ', '\r', '\n']),
                    "case {i}: {:?}",
                    t.path
                );
            }
        }
    }
}

#[test]
fn login_replies_from_hams_com_are_total_and_only_a_clean_success_is_a_member() {
    // Tests [@ANCHOR: ham_proxy_login_answer_from_reply]
    let ok = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"result\":{\"status\":\"success\",\"callsign\":\"W1AW\"}}";
    let mut r = Rng(0xAB_CDEF);
    for i in 0..ROUNDS * 2 {
        let text = String::from_utf8_lossy(&mutate(
            &mut r,
            ok.as_bytes(),
            b"{\"result\":[],\"status\":null}",
        ))
        .to_string();
        if let HttpAnswer::Member { callsign, .. } = answer_from_reply(&text) {
            assert!(
                text.contains(&callsign) && text.contains("success"),
                "case {i}: {text:?}"
            );
        }
    }
    // Nesting far past any parser's depth limit, huge numbers, a body of only whitespace.
    let deep = format!(
        "HTTP/1.1 200 OK\r\n\r\n{}{}",
        "[".repeat(200_000),
        "]".repeat(200_000)
    );
    assert!(matches!(answer_from_reply(&deep), HttpAnswer::Refused));
    let deep_obj = format!(
        "HTTP/1.1 200 OK\r\n\r\n{}1{}",
        "{\"result\":".repeat(100_000),
        "}".repeat(100_000)
    );
    assert!(matches!(answer_from_reply(&deep_obj), HttpAnswer::Refused));
    for t in [
        "HTTP/1.1 200 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\n\r\n   ",
        "HTTP/1.1 200 OK\r\n\r\n{\"result\":{\"status\":\"success\",\"callsign\":1}}",
        "HTTP/1.1 200 OK\r\n\r\n{\"result\":{\"status\":\"success\"}}",
        "HTTP/1.1 200 OK\r\n\r\n{\"result\":{\"status\":[\"success\"],\"callsign\":\"W1AW\"}}",
        "HTTP/1.1 200 OK\r\n\r\n\u{feff}{\"result\":{\"status\":\"success\",\"callsign\":\"W1AW\"}}",
    ] {
        assert!(matches!(answer_from_reply(t), HttpAnswer::Refused), "{t:?}");
    }
}

/// A well-formed AAAA response for `a.ham` with one answer.
fn dns_reply() -> Vec<u8> {
    let mut p = vec![0x48, 0x41, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
    p.extend_from_slice(&[1, b'a', 3, b'h', b'a', b'm', 0, 0, 28, 0, 1]);
    p.extend_from_slice(&[0xC0, 12, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16]);
    p.extend_from_slice(&Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).octets());
    p
}

#[test]
fn dns_answers_are_total_at_every_truncation_and_under_mutation() {
    // Tests [@ANCHOR: ham_proxy_parse_aaaa]
    // Tests [@ANCHOR: ham_proxy_resolve_skip_name]
    // Tests [@ANCHOR: ham_proxy_authenticated_tlsa]
    let good = dns_reply();
    assert_eq!(parse_aaaa(&good).len(), 1);
    for n in 0..=good.len() {
        let _ = parse_aaaa(&good[..n]);
        let _ = parse_tlsa(&good[..n]);
    }
    let mut r = Rng(0xD25);
    let query = tlsa_query("a.ham", 443, 0x4841);
    for i in 0..ROUNDS * 4 {
        let p = mutate(&mut r, &good, &good);
        let found = parse_aaaa(&p);
        assert!(
            found.len() <= usize::from(p.get(7).copied().unwrap_or(0)).max(1) * 256,
            "case {i}"
        );
        let _ = parse_tlsa(&p);
        let _ = authenticated_tlsa(&query, &p);
    }
    // Compression pointers that loop or point past the end, and a name that never ends.
    let mut looping = vec![
        0, 1, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0, 0xC0, 12, 0, 28, 0, 1,
    ];
    looping.extend_from_slice(&[0xC0, 12, 0, 28, 0, 1, 0, 0, 0, 1, 0, 16]);
    looping.extend_from_slice(&[0; 16]);
    let _ = parse_aaaa(&looping);
    let _ = parse_aaaa(&[0xC0; 5000]);
    let _ = parse_aaaa(&[0x3F; 5000]);
    let mut huge_counts = good.clone();
    huge_counts[4..8].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    assert!(parse_aaaa(&huge_counts).len() <= 1);
}

#[test]
fn dns_queries_for_any_host_text_are_well_formed() {
    // Tests [@ANCHOR: ham_proxy_aaaa_query]
    let mut r = Rng(0x0A0A);
    for _ in 0..ROUNDS {
        let host: String = (0..r.below(400))
            .map(|_| {
                *r.pick(&[
                    'a',
                    'Z',
                    '9',
                    '-',
                    '.',
                    '.',
                    '\u{e9}',
                    '\u{1f4a1}',
                    '\0',
                    ' ',
                ])
            })
            .collect();
        let q = aaaa_query(&host, 7);
        // 12-byte header, then length-prefixed labels, none over 63 bytes, until the root label (an empty label in the host ends the name early).
        let mut i = 12;
        while q[i] != 0 {
            assert!(q[i] <= 63, "{host:?}");
            i += 1 + usize::from(q[i]);
        }
        assert!(
            q.len() == i + 5 || host.trim_end_matches('.').split('.').any(str::is_empty),
            "{host:?}"
        );
    }
}

#[test]
fn private_space_hidden_inside_ipv6_is_never_connectable() {
    // Tests [@ANCHOR: ham_proxy_address_allowed]
    let mut r = Rng(0x6006);
    for i in 0..ROUNDS * 10 {
        let mut s = [0u16; 8];
        for x in &mut s {
            let rnd = r.next() as u16;
            *x = *r.pick(&[
                0, 0, 0xffff, 0x64, 0xff9b, 0x2002, 0xfe80, 0xfc00, 0xfd12, rnd,
            ]);
        }
        let ip = Ipv6Addr::from(s);
        let v4 = |hi: u16, lo: u16| {
            std::net::Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8)
        };
        let allowed = address_allowed(&IpAddr::V6(ip));
        if ip.to_ipv4_mapped().is_some()
            || ip.is_loopback()
            || ip.is_unspecified()
            || ip.is_multicast()
        {
            assert!(!allowed, "case {i}: {ip}");
        }
        let embedded = if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || (s[..6] == [0; 6] && s[6] != 0) {
            Some(v4(s[6], s[7]))
        } else if s[0] == 0x2002 {
            Some(v4(s[1], s[2]))
        } else {
            None
        };
        if embedded.is_some_and(|e| !address_allowed(&IpAddr::V4(e))) {
            assert!(!allowed, "case {i}: {ip} carries a refused IPv4 address");
        }
        if s[0] & 0xFE00 == 0xFC00 || s[0] & 0xFFC0 == 0xFE80 {
            assert!(!allowed, "case {i}: {ip}");
        }
    }
}

/// A signing key and a signed list around `payload`.
fn signed(k: &PKey<openssl::pkey::Private>, payload: &[u8]) -> String {
    let sig = openssl::sign::Signer::new_without_digest(k)
        .unwrap()
        .sign_oneshot_to_vec(payload)
        .unwrap();
    format!(
        "{{\"payload\":\"{}\",\"signature\":\"{}\"}}",
        openssl::base64::encode_block(payload),
        openssl::base64::encode_block(&sig)
    )
}

#[test]
fn signed_whitelist_text_is_refused_cleanly_however_it_is_broken() {
    // Tests [@ANCHOR: hams_net_core_signed_list_verify_list]
    let k = PKey::generate_ed25519().unwrap();
    let raw = k.raw_public_key().unwrap();
    let payload = br#"{"version":1,"expires":"2999-01-01T00:00:00Z","entries":[{"host":"example.org","paths":["/a"]},{"host":"b.example"}]}"#;
    let good = signed(&k, payload);
    assert!(verify_list(&good, &raw, 100).is_ok());
    let mut r = Rng(0x5160);
    for i in 0..ROUNDS * 2 {
        // Broken wrapper text: nothing may verify, nothing may panic.
        let text = String::from_utf8_lossy(&mutate(&mut r, good.as_bytes(), payload)).to_string();
        if text != good {
            assert!(
                verify_list(&text, &raw, 100).is_err() || text.contains("payload"),
                "case {i}"
            );
        }
        // Broken payload under a valid signature: the parser sees it, and still ends in a value or an error.
        let p = mutate(&mut r, payload, b"[{\"host\":1}]\"paths\":null");
        let _ = verify_list(&signed(&k, &p), &raw, 100);
    }
    for text in [
        String::new(),
        "{".repeat(100_000),
        format!("{}0{}", "[".repeat(100_000), "]".repeat(100_000)),
        "null".into(),
        "{\"payload\":null,\"signature\":[]}".into(),
        format!(
            "{{\"payload\":\"{}\",\"signature\":\"AA==\"}}",
            "A".repeat(4_000_000)
        ),
    ] {
        assert!(verify_list(&text, &raw, 100).is_err());
    }
    // A signed payload nested far past the parser's depth limit, and with a short or empty key.
    let deep = format!(
        "{{\"expires\":\"2999-01-01T00:00:00Z\",\"entries\":{}{}}}",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert!(verify_list(&signed(&k, deep.as_bytes()), &raw, 100).is_err());
    assert!(verify_list(&good, &[], 100).is_err());
    assert!(verify_list(&good, &raw[..31], 100).is_err());
}

#[test]
fn whitelist_paths_cannot_climb_out_of_their_prefix() {
    // Tests [@ANCHOR: ham_proxy_policy_permits]
    let k = PKey::generate_ed25519().unwrap();
    let payload = br#"{"expires":"2999-01-01T00:00:00Z","entries":[{"host":"example.org","paths":["/ham"]}]}"#;
    let wl = verify_list(&signed(&k, payload), &k.raw_public_key().unwrap(), 1).unwrap();
    let policy = ham_proxy::policy::Policy::new(wl, "W1AW", Box::new(std::io::sink())).unwrap();
    assert!(policy.permits("example.org", "/ham/x"));
    for path in [
        "/ham/../secret",
        "/ham/%2e%2e/secret",
        "/ham/%2E%2e/secret",
        "/ham/..%2fsecret",
        "/ham\\..\\secret",
        "/ham/..;x/secret",
        "/ham/.%00/x",
        "/ham%2f../x",
        "/hamster",
        "/ham%00/../x",
        "/other",
        "ham/x",
        "",
    ] {
        assert!(!policy.permits("example.org", path), "{path:?}");
    }
    let seeds = [
        "/ham/a",
        "/ham/../b",
        "/ham/%2e%2e/c",
        "/ham?x=/../y",
        "/ham#/../z",
        "/ham\\a",
    ];
    let mut r = Rng(0xFA11);
    for i in 0..ROUNDS * 4 {
        let seed = r.pick(&seeds).as_bytes().to_vec();
        let path = String::from_utf8_lossy(&mutate(&mut r, &seed, b"/..%2e/")).to_string();
        if policy.permits("example.org", &path) {
            let p = path.split(['?', '#']).next().unwrap();
            assert!(
                p == "/ham" || p.starts_with("/ham/"),
                "case {i}: {path:?} left the prefix"
            );
            let dec = p
                .replace("%2e", ".")
                .replace("%2E", ".")
                .replace("%2f", "/")
                .replace("%2F", "/");
            assert!(
                !dec.split(['/', '\\']).any(|s| s == ".."),
                "case {i}: {path:?} climbs"
            );
        }
    }
}

#[test]
fn session_proofs_with_hostile_headers_are_refused_or_anonymous_never_a_member() {
    // Tests [@ANCHOR: ham_proxy_session_check]
    let s = Sessions::default();
    let values = [
        "",
        "0",
        "-1",
        "18446744073709551615",
        "18446744073709551616",
        "+5",
        "1e9",
        "abc",
        "a b",
        "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        "\u{e9}",
        "0000000000000000",
        "ffffffffffffffffffffffffffffffff",
    ];
    let mut r = Rng(0x5E55);
    for i in 0..ROUNDS * 2 {
        let mut head = String::from("GET /a HTTP/1.1\r\nHost: h\r\n");
        for n in [
            "X-Ham-Session",
            "X-Ham-Ts",
            "X-Ham-Nonce",
            "X-Ham-Mac",
            "X-Ham-Body-Sha256",
        ] {
            if r.below(4) != 0 {
                head.push_str(&format!("{n}: {}\r\n", r.pick(&values)));
            }
        }
        head.push_str("\r\n");
        let now = *r.pick(&[0, 1, 1_000_000, u64::MAX]);
        match s.check(&head, now) {
            Ok(None) => assert!(!head.contains("X-Ham-Session"), "case {i}"),
            Ok(Some(who)) => panic!("case {i}: an unknown session named {who}"),
            Err(_) => {}
        }
    }
}

#[test]
fn error_type_formats_without_panicking() {
    for e in [
        ProxyError::BadRequest,
        ProxyError::Tls("\0".into()),
        ProxyError::NotWhitelisted("\u{1f4a1}".repeat(1000)),
    ] {
        assert!(!e.to_string().is_empty());
    }
}
