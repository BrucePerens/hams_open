use super::*;

#[test]
fn only_an_unambiguous_origin_form_head_gets_a_target() {
    // Tests [@ANCHOR: ham_proxy_unambiguous_head]
    // Tests [@ANCHOR: ham_proxy_request_target]
    let ok = "GET /a HTTP/1.1\r\nHost: Site.Example.\r\nAccept: */*\r\n\r\n";
    assert_eq!(
        request_target(ok),
        Some(("site.example".into(), "443".into(), "/a".into()))
    );
    for bad in [
        // two Host headers: the site may pick the one the whitelist did not check
        "GET /a HTTP/1.1\r\nHost: ok.example\r\nHost: evil.example\r\n\r\n",
        // a header the checker does not see as Host but a lenient site does
        "GET /a HTTP/1.1\r\nHost: ok.example\r\nHost : evil.example\r\n\r\n",
        "GET /a HTTP/1.1\r\nHost: ok.example\r\n Host: evil.example\r\n\r\n",
        // absolute-form and CONNECT targets
        "GET http://evil.example/a HTTP/1.1\r\nHost: ok.example\r\n\r\n",
        "CONNECT evil.example:443 HTTP/1.1\r\nHost: ok.example\r\n\r\n",
        // bare LF or CR inside a line
        "GET /a HTTP/1.1\r\nHost: ok.example\nHost: evil.example\r\n\r\n",
        "GET /a HTTP/1.1\r\nHost: ok.example\rHost: evil.example\r\n\r\n",
        // extra request-line parts, no Host
        "GET /a /b HTTP/1.1\r\nHost: ok.example\r\n\r\n",
        "GET /a HTTP/1.1\r\nAccept: */*\r\n\r\n",
    ] {
        assert_eq!(request_target(bad), None, "{bad:?}");
    }
}

#[test]
fn a_reply_whose_head_passes_the_cap_is_streamed_without_losing_a_byte() {
    // Tests [@ANCHOR: ham_proxy_relay_response]
    // No blank line within MAX_HEAD: not HTML as far as the relay can tell, so every byte the site sent goes on.
    let reply: Vec<u8> = (0..MAX_HEAD + 100_000)
        .map(|i| b'a' + (i % 23) as u8)
        .collect();
    let mut ham = Vec::new();
    relay_response(&mut &reply[..], &mut ham, "site.example", "/", None).unwrap();
    assert_eq!(ham.len(), reply.len());
    assert!(ham == reply);
}

#[test]
fn the_signed_target_is_the_origin_form_of_the_request_line() {
    // Tests [@ANCHOR: ham_proxy_origin_target]
    for (head, want) in [
        ("GET /a?x=1 HTTP/1.1\r\nHost: h\r\n\r\n", "/a?x=1"),
        ("GET http://h.example/p/q?z HTTP/1.1\r\n\r\n", "/p/q?z"),
        ("GET https://h.example HTTP/1.1\r\n\r\n", "/"),
        ("", "/"),
    ] {
        assert_eq!(origin_target(head.as_bytes()), want, "{head:?}");
    }
}
