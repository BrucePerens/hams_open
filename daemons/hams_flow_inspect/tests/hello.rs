//! Readers for hello bytes, against bytes captured from OpenSSL 3.5 and OpenSSH 10.0 (tests/fixtures) and variants derived from them.
#![allow(clippy::unwrap_used)]
use hams_flow_inspect::hello::{client_hello, dns, plain_start, server_hello, ssh_kexinit, Check};

fn fx(name: &str) -> Vec<u8> {
    let p = format!("{}/tests/fixtures/{name}.hex", env!("CARGO_MANIFEST_DIR"));
    let s = std::fs::read_to_string(p).unwrap();
    (0..s.trim().len() / 2)
        .map(|i| u8::from_str_radix(&s.trim()[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn bad(c: Check) -> bool {
    matches!(c, Check::Bad(_))
}

// Tests [@ANCHOR: hams_flow_inspect_client_hello]
// Tests [@ANCHOR: hams_flow_inspect_cursor_take]
// Tests [@ANCHOR: hams_flow_inspect_only_none]
// Tests [@ANCHOR: hams_flow_inspect_skip_list]
// Tests [@ANCHOR: hams_flow_inspect_tls_header]
#[test]
fn a_real_openssl_client_hello_is_refused_and_the_rfc9150_one_passes() {
    assert!(bad(client_hello(&fx("client_hello_trim"))));
    assert_eq!(client_hello(&fx("client_hello_9150")), Check::Ok);
}

#[test]
fn a_tls12_null_suite_is_refused() {
    assert!(bad(client_hello(&fx("client_hello_null_sha256"))));
}

#[test]
fn a_hello_cut_short_is_more_until_the_suites_are_in_and_never_ok() {
    let h = fx("client_hello_9150");
    for n in 0..h.len() {
        let r = client_hello(&h[..n]);
        assert!(r == Check::More || r == Check::Ok, "{n}: {r:?}");
    }
    assert_eq!(
        client_hello(&h[..h.len() / 2]),
        Check::Ok,
        "the suite list is early in the hello"
    );
    assert_eq!(client_hello(&h[..20]), Check::More);
}

#[test]
fn a_bad_suite_is_refused_as_soon_as_it_is_seen() {
    let h = fx("client_hello_trim");
    assert_eq!(client_hello(&h[..30]), Check::More);
    assert!(bad(client_hello(&h[..200])));
}

#[test]
fn something_that_is_not_a_client_hello_is_refused() {
    assert!(bad(client_hello(b"GET / HTTP/1.1\r\n\r\n")));
    assert!(bad(client_hello(&fx("server_hello_9150"))));
    assert!(bad(client_hello(&fx("ssh_client_none"))));
}

// Tests [@ANCHOR: hams_flow_inspect_server_hello]
#[test]
fn a_real_openssl_server_hello_is_refused_and_the_rfc9150_one_passes() {
    assert!(bad(server_hello(&fx("server_hello_trim"))));
    assert_eq!(server_hello(&fx("server_hello_9150")), Check::Ok);
    assert_eq!(server_hello(&fx("server_hello_9150")[..20]), Check::More);
    assert!(bad(server_hello(&fx("client_hello_9150"))));
}

// Tests [@ANCHOR: hams_flow_inspect_ssh_kexinit]
#[test]
fn real_ssh_kexinit_lists_are_refused_and_the_none_ones_pass_in_both_directions() {
    for who in ["client", "server"] {
        assert!(bad(ssh_kexinit(&fx(&format!("ssh_{who}_trim")))), "{who}");
        assert_eq!(
            ssh_kexinit(&fx(&format!("ssh_{who}_none"))),
            Check::Ok,
            "{who}"
        );
    }
}

#[test]
fn an_ssh_start_cut_short_is_more_and_a_second_cipher_in_a_list_is_refused() {
    let k = fx("ssh_client_none");
    let mut ok = false;
    for n in 0..=k.len() {
        let r = ssh_kexinit(&k[..n]);
        assert!(r == Check::More || r == Check::Ok, "{n}: {r:?}");
        assert!(!ok || r == Check::Ok, "{n}: stays decided");
        ok = r == Check::Ok;
    }
    assert!(ok);
    assert_eq!(ssh_kexinit(&k[..10]), Check::More);
    let mut two = k.clone();
    let at = two.windows(4).position(|w| w == b"none").unwrap();
    two[at..at + 4].copy_from_slice(b"nonf");
    assert!(bad(ssh_kexinit(&two)));
    assert!(bad(ssh_kexinit(b"SSH-1.99-old\r\n")));
    assert!(bad(ssh_kexinit(&fx("client_hello_9150"))));
}

// Tests [@ANCHOR: hams_flow_inspect_plain_start]
#[test]
fn plain_start_refuses_tls_records_ssh_banners_and_connect() {
    assert!(bad(plain_start(&fx("client_hello_trim"))));
    assert!(bad(plain_start(&fx("ssh_client_trim"))));
    assert!(bad(plain_start(b"CONNECT example.com:443 HTTP/1.1\r\n")));
    assert!(bad(plain_start(&[0x17, 3, 3, 0, 5])));
    assert_eq!(plain_start(b"GET / HTTP/1.1\r\n"), Check::Ok);
    assert_eq!(plain_start(b"HTTP/1.1 200 OK\r\n"), Check::Ok);
    assert_eq!(plain_start(b"POST /x HTTP/1.1\r\n"), Check::Ok);
}

#[test]
fn plain_start_waits_while_the_bytes_could_still_be_a_forbidden_start() {
    for p in [&b"S"[..], b"SSH", b"CONN", b"CONNECT", &[0x16], &[0x16, 3]] {
        assert_eq!(plain_start(p), Check::More, "{p:?}");
    }
    assert_eq!(plain_start(b"SX"), Check::Ok);
    assert_eq!(plain_start(&[0x16, 5, 5]), Check::Ok);
}

// Tests [@ANCHOR: hams_flow_inspect_dns]
#[test]
fn dns_wants_a_query_header_and_not_an_ssh_banner() {
    let q = [
        0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 3, b'w', b'w', b'w', 0, 0, 1, 0, 1,
    ];
    assert_eq!(dns(&q), Check::Ok);
    assert!(bad(dns(&q[..11])));
    let mut ssh = q;
    ssh[..4].copy_from_slice(b"SSH-");
    assert!(bad(dns(&ssh)));
    let mut two = q;
    two[5] = 2;
    assert!(bad(dns(&two)));
    assert!(bad(dns(&fx("client_hello_9150")[..40])));
}
