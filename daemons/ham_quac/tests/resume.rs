//! Session resumption of HAM-0029 section 16: the ticket, the resumed hello and answer, the fallback, and every fail-closed path.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use ham_quac::band::{fetch, Band, Dir, CLIENT_ADDR, SERVER_ADDR};
use ham_quac::peer::{Client, Event};
use ham_quac::wire::{parse_hello_part, ResumeAnswer, RESUME_ANSWER};

/// A world whose server issues tickets, with one full handshake done so that both ends hold a ticket.
fn with_ticket() -> World {
    let mut w = world();
    w.server.ticket_minutes = 10_080;
    let mut band = Band::new();
    assert!(fetch(
        &mut band,
        &mut w.client,
        &mut w.server,
        SERVER_NAME,
        GET,
        NOW
    )
    .is_some());
    assert_eq!(w.client.ticket_count(), 1);
    assert_eq!(w.server.ticket_count(), 1);
    assert_eq!(w.acted.borrow().len(), 1);
    w
}

fn fetch_at(w: &mut World, req: &[u8], now: u64) -> (Option<Vec<u8>>, Band) {
    let mut band = Band::new();
    let got = fetch(
        &mut band,
        &mut w.client,
        &mut w.server,
        SERVER_NAME,
        req,
        now,
    );
    (got, band)
}

fn size(p: &[Vec<u8>]) -> usize {
    p.iter().map(Vec::len).sum()
}

// Tests [@ANCHOR: quac_server_issue_ticket]
// Tests [@ANCHOR: quac_client_keep_ticket]
// Tests [@ANCHOR: quac_client_emit_resume]
// Tests [@ANCHOR: quac_client_on_resume_answer]
// Tests [@ANCHOR: quac_resume_hello_encode]
// Tests [@ANCHOR: quac_resume_answer_encode]
// Tests [@ANCHOR: quac_band_fetch_on]
// Tests [@ANCHOR: quac_peer_client_resume_hello_for_test]
// Tests [@ANCHOR: quac_peer_server_remove_ticket]
// Tests [@ANCHOR: quac_peer_server_resumed_flight]
// Tests [@ANCHOR: quac_wire_resumeanswer_signed_bytes]
// Tests [@ANCHOR: quac_wire_resumeanswer_tag_text]
// Tests [@ANCHOR: quac_wire_resumehello_signed_bytes]
// Tests [@ANCHOR: quac_wire_resumehello_tag_text]
#[test]
fn a_resumed_opening_is_82_bytes_in_one_turnaround_and_issues_no_ticket() {
    let mut w = with_ticket();
    let (got, band) = fetch_at(&mut w, GET, NOW + 10);
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(band.opening_bytes(Dir::Up), 44);
    assert_eq!(band.opening_bytes(Dir::Down), 38);
    assert_eq!(band.turnarounds(), 1);
    assert_eq!(w.acted.borrow().len(), 2);
    assert_eq!(
        w.server.ticket_count(),
        1,
        "a resumed connection issues no ticket"
    );
    // and the same ticket serves again, in any number of uses
    let (got, band) = fetch_at(&mut w, GET, NOW + 20);
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(
        band.opening_bytes(Dir::Up) + band.opening_bytes(Dir::Down),
        82
    );
}

// Tests [@ANCHOR: quac_resume_hello_decode]
// Tests [@ANCHOR: quac_resume_answer_decode]
#[test]
fn the_resumed_hello_and_answer_round_trip_and_a_reserved_flag_bit_drops_the_hello() {
    let mut w = with_ticket();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let part = parse_hello_part(&pk[0]).unwrap();
    let rh = ham_quac::wire::ResumeHello::decode(part.bytes).unwrap();
    assert_eq!(rh.encode(), part.bytes);
    let mut bad = part.bytes.to_vec();
    bad[6] |= 2;
    assert!(ham_quac::wire::ResumeHello::decode(&bad).is_none());
    let r = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    let ans = ResumeAnswer::decode(parse_hello_part(&r[0]).unwrap().bytes).unwrap();
    assert!(ans.resumed);
    assert_eq!(ResumeAnswer::decode(&ans.encode()), Some(ans));
}

// Tests [@ANCHOR: quac_server_resume_hello]
#[test]
fn a_resumed_hello_with_a_wrong_tag_another_callsign_or_an_ended_ticket_is_dropped_silently() {
    let mut w = with_ticket();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    // a changed tag byte
    let mut bad = pk[0].clone();
    let n = bad.len();
    bad[n - 1] ^= 1;
    assert!(w.server.handle(CLIENT_ADDR, &bad, NOW + 10).is_empty());
    // another callsign (with a tag made for it)
    let other = w
        .client
        .resume_hello_for_test(SERVER_NAME, "K1ABD", (NOW + 10) as u32, GET)
        .unwrap();
    assert!(w.server.handle(CLIENT_ADDR, &other[0], NOW + 10).is_empty());
    // the same hello after the end of the ticket (7 days)
    let late = NOW + 7 * 86400 + 60;
    assert!(w.server.handle(CLIENT_ADDR, &pk[0], late).is_empty());
    assert_eq!(w.server.ticket_count(), 0, "an ended ticket is forgotten");
    assert_eq!(w.acted.borrow().len(), 1, "nothing was acted on");
}

// Tests [@ANCHOR: quac_server_resume_hello]
// Tests [@ANCHOR: quac_client_on_resume_answer]
#[test]
fn an_unknown_ticket_brings_result_1_and_the_client_falls_back_to_the_cache_hello() {
    let mut w = with_ticket();
    w.server.forget_tickets();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let r = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    assert_eq!(r[0].len(), 22);
    let part = parse_hello_part(&r[0]).unwrap();
    assert_eq!(part.ty, RESUME_ANSWER);
    assert!(!ResumeAnswer::decode(part.bytes).unwrap().resumed);
    assert_eq!(w.acted.borrow().len(), 1);
    let (got, band) = fetch_at(&mut w, GET, NOW + 20);
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(band.opening_bytes(Dir::Up), 44 + 151);
    assert_eq!(band.opening_bytes(Dir::Down), 22 + 132);
    assert_eq!(band.turnarounds(), 2);
    assert_eq!(
        w.server.ticket_count(),
        1,
        "the new handshake issued a new ticket"
    );
    // a server that lost everything: the ticket, then the certificate, then the large hello
    w.server = server_of(&w.pki, &w.sid, &w.acted);
    w.server.ticket_minutes = 10_080;
    let (got, band) = fetch_at(&mut w, GET, NOW + 30);
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(band.turnarounds(), 3);
}

// Tests [@ANCHOR: quac_server_resume_hello]
#[test]
fn a_replayed_resumed_hello_brings_the_stored_flight_at_most_4_times_and_never_a_second_action() {
    let mut w = with_ticket();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let first = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    assert_eq!(w.acted.borrow().len(), 2);
    for _ in 0..4 {
        assert_eq!(w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10), first);
    }
    assert!(w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10).is_empty());
    // from another address: at most three times its size
    let other = w.server.handle(99, &pk[0], NOW + 10);
    assert!(size(&other) <= 3 * pk[0].len());
    assert_eq!(w.acted.borrow().len(), 2, "never a second action");
}

// Tests [@ANCHOR: quac_server_resume_hello]
// Tests [@ANCHOR: quac_server_on_data]
#[test]
fn a_replayed_resumed_hello_is_not_sent_again_once_a_packet_with_a_correct_tag_arrived() {
    let mut w = with_ticket();
    let (mut p, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let flight = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    let Event::Established(mut conn) = w.client.on_packet(&mut p, &flight[0], NOW + 10) else {
        panic!("not resumed")
    };
    assert!(conn.resumed);
    conn.on_data(SERVER_ADDR, &flight[1]).unwrap();
    assert_eq!(conn.response(0), Some(&b"200 ok"[..]));
    let req = conn.send_request(GET).1.remove(0);
    assert!(!w.server.handle(CLIENT_ADDR, &req, NOW + 11).is_empty());
    assert!(w.server.handle(CLIENT_ADDR, &pk[0], NOW + 11).is_empty());
}

// Tests [@ANCHOR: quac_server_resume_hello]
#[test]
fn the_time_rule_of_a_resumed_hello_decides_whether_it_is_acted_on() {
    // (hello time offset from NOW+100 (None = zero), server time offset, server clock, a second hello with time not above the last)
    let t0 = NOW + 100;
    for (case, time, server_now, clock) in [
        ("time zero", 0u64, t0, true),
        ("outside the window", t0 - 301, t0, true),
        ("a server with no clock", t0, t0, false),
    ] {
        let mut w = with_ticket();
        w.server.has_clock = clock;
        let hello = w
            .client
            .resume_hello_for_test(SERVER_NAME, "K1ABC", time as u32, GET)
            .unwrap();
        let r = w.server.handle(CLIENT_ADDR, &hello[0], server_now);
        assert!(!r.is_empty(), "{case}: answered");
        assert!(
            size(&r) <= 3 * hello[0].len(),
            "{case}: at most three times its size"
        );
        assert_eq!(w.acted.borrow().len(), 1, "{case}: not acted on");
    }
    // a time that does not rise: the first is acted on, a lower one is not
    let mut w = with_ticket();
    let hi = w
        .client
        .resume_hello_for_test(SERVER_NAME, "K1ABC", t0 as u32, GET)
        .unwrap();
    let lo = w
        .client
        .resume_hello_for_test(SERVER_NAME, "K1ABC", t0 as u32 - 5, GET)
        .unwrap();
    assert!(!w.server.handle(CLIENT_ADDR, &hi[0], t0).is_empty());
    assert_eq!(w.acted.borrow().len(), 2);
    assert!(size(&w.server.handle(CLIENT_ADDR + 1, &lo[0], t0)) <= 3 * lo[0].len());
    assert_eq!(w.acted.borrow().len(), 2, "a lower time is not new");
    // the answer-only case: the client takes it and sends the request again as an ordinary stream
    let mut w = with_ticket();
    w.client.has_clock = false;
    let (got, _) = fetch_at(&mut w, GET, NOW + 10);
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(
        w.acted.borrow().len(),
        2,
        "acted once, on the stream after the answer"
    );
}

// Tests [@ANCHOR: quac_server_resume_hello]
// Tests [@ANCHOR: quac_client_emit_resume]
#[test]
fn a_request_that_is_not_idempotent_is_not_accepted_in_a_resumed_hello_and_goes_on_a_stream_after_the_answer(
) {
    let mut w = with_ticket();
    // the server refuses one that arrives
    let hello = w
        .client
        .resume_hello_for_test(SERVER_NAME, "K1ABC", (NOW + 10) as u32, POST)
        .unwrap();
    assert!(w.server.handle(CLIENT_ADDR, &hello[0], NOW + 10).is_empty());
    assert_eq!(w.acted.borrow().len(), 1);
    // the client leaves it out of the hello and sends it after the answer: one more turnaround
    let (got, band) = fetch_at(&mut w, POST, NOW + 20);
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(w.acted.borrow().last().unwrap().as_slice(), POST);
    assert_eq!(w.acted.borrow().len(), 2, "acted once");
    assert_eq!(band.opening_bytes(Dir::Up), 44);
}

// Tests [@ANCHOR: quac_server_issue_ticket]
// Tests [@ANCHOR: quac_client_keep_ticket]
#[test]
fn a_ticket_ends_at_the_earliest_of_its_lifetime_and_the_expiry_of_either_chain_and_is_capped_at_45_days(
) {
    let mut w = world();
    w.server.ticket_minutes = u16::MAX;
    fetch_at(&mut w, GET, NOW);
    assert_eq!(
        w.client.ticket_end(SERVER_NAME),
        Some(NOW + 64_800 * 60),
        "45 days"
    );
    let mut w = world_with(NOW - YEAR, NOW + 7200, NOW + YEAR);
    w.server.ticket_minutes = 10_080;
    fetch_at(&mut w, GET, NOW);
    let end = w.client.ticket_end(SERVER_NAME).unwrap();
    assert!(
        end <= NOW + 7200 && end > NOW + 7200 - 60,
        "the client certificate ends it"
    );
    let mut w = world_with(NOW - YEAR, NOW + YEAR, NOW + 3600);
    w.server.ticket_minutes = 10_080;
    fetch_at(&mut w, GET, NOW);
    let end = w.client.ticket_end(SERVER_NAME).unwrap();
    assert!(
        end <= NOW + 3600 && end > NOW + 3600 - 60,
        "the server certificate ends it"
    );
    // and after that time the server refuses the ticket
    let hello = w
        .client
        .resume_hello_for_test(SERVER_NAME, "K1ABC", (NOW + 3601) as u32, GET)
        .unwrap();
    assert!(w
        .server
        .handle(CLIENT_ADDR, &hello[0], NOW + 3601)
        .is_empty());
    // a server that sets the lifetime to zero refuses resumption
    let mut w = world();
    w.server.ticket_minutes = 0;
    fetch_at(&mut w, GET, NOW);
    assert_eq!(w.client.ticket_count(), 0);
    assert_eq!(w.server.ticket_count(), 0);
}

// Tests [@ANCHOR: quac_server_add_crl]
// Tests [@ANCHOR: quac_server_resume_hello]
#[test]
fn a_ticket_is_refused_when_either_chain_is_revoked_at_the_verifiers_time() {
    // the client's chain, on a list the server takes in: the ticket ends at once
    let mut w = with_ticket();
    let crl = w.pki.crl(&[100]);
    assert!(w.server.add_crl_pem(&crl, NOW + 5));
    assert_eq!(w.server.ticket_count(), 0);
    let (got, _) = fetch_at(&mut w, GET, NOW + 10);
    assert!(
        got.is_none(),
        "the large hello of a revoked certificate is dropped"
    );
    // a list that arrives without the purge: judged at the next use, then the ticket is forgotten
    let mut w = with_ticket();
    let crl = w.pki.crl(&[100]);
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    assert!(w.server.trust_mut().add_crl_pem(&crl));
    assert!(w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10).is_empty());
    assert_eq!(w.server.ticket_count(), 0);
    // the server's chain (serial 200), on the client's list: the client drops the ticket and does not use it
    let mut w = with_ticket();
    assert!(w.client.add_crl_pem(&w.pki.crl(&[200]), NOW + 5));
    assert_eq!(w.client.ticket_count(), 0);
    // a server hello that is resumed with a server chain revoked on the client's side is not taken
    let mut w = with_ticket();
    let (mut p, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let flight = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    assert!(w.client.trust_mut().add_crl_pem(&w.pki.crl(&[200])));
    assert!(matches!(
        w.client.on_packet(&mut p, &flight[0], NOW + 10),
        Event::Nothing
    ));
}

// Tests [@ANCHOR: quac_client_on_resume_answer]
#[test]
fn a_forged_answer_is_dropped_and_a_forged_result_1_only_brings_a_hello_without_any_action_twice() {
    let mut w = with_ticket();
    let (mut p, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let flight = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    // a changed tag byte in the real answer
    let mut bad = flight[0].clone();
    let n = bad.len();
    bad[n - 1] ^= 1;
    assert!(matches!(
        w.client.on_packet(&mut p, &bad, NOW + 10),
        Event::Nothing
    ));
    assert!(matches!(
        w.client.on_packet(&mut p, &flight[0], NOW + 10),
        Event::Established(_)
    ));
    // a forged result 1 to a hello whose request is not idempotent: the hello held no request
    let mut w = with_ticket();
    let (mut p, pk) = w.client.open(SERVER_NAME, POST, NOW + 10);
    let id = parse_hello_part(&pk[0]).unwrap().src.to_vec();
    let forged = ham_quac::wire::hello_packets(
        RESUME_ANSWER,
        &id,
        &[],
        &ResumeAnswer {
            callsign: "W1XYZ".into(),
            resumed: false,
            nonce: [0; 8],
            tag: [0; 8],
        }
        .encode(),
    );
    let Event::Resend(large) = w.client.on_packet(&mut p, &forged[0], NOW + 10) else {
        panic!("no fallback hello")
    };
    assert_eq!(
        w.acted.borrow().len(),
        1,
        "nothing was acted on by the resumed hello"
    );
    assert!(!w.server.handle(CLIENT_ADDR, &large[0], NOW + 10).is_empty());
    assert_eq!(
        w.acted.borrow().len(),
        2,
        "the request is acted on once, by the hello of 4.1"
    );
}

// Tests [@ANCHOR: quac_server_issue_ticket]
#[test]
fn a_server_keeps_at_most_4_live_tickets_for_one_client_certificate_and_drops_the_oldest() {
    let mut w = world();
    w.server.ticket_minutes = 10_080;
    let mut first = None;
    for i in 0..5 {
        // a client of the same certificate that has never met the server
        let mut c = Client::new(w.cid.clone(), w.pki.trust());
        let mut band = Band::new();
        assert!(fetch(&mut band, &mut c, &mut w.server, SERVER_NAME, GET, NOW + i).is_some());
        if i == 0 {
            first = Some(c);
        }
    }
    assert_eq!(w.server.ticket_count(), 4);
    let mut c = first.unwrap();
    let (_, pk) = c.open(SERVER_NAME, GET, NOW + 20);
    let r = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 20);
    assert_eq!(r[0].len(), 22, "the oldest ticket is unknown now");
}

// Tests [@ANCHOR: quac_server_handle]
#[test]
fn a_class_3_packet_on_a_resumed_connection_is_refused() {
    let mut w = with_ticket();
    let (mut p, pk) = w.client.open(SERVER_NAME, GET, NOW + 10);
    let flight = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 10);
    let Event::Established(mut conn) = w.client.on_packet(&mut p, &flight[0], NOW + 10) else {
        panic!("not resumed")
    };
    let mut data = conn.send_request(GET).1.remove(0);
    data[0] = 0x41;
    assert!(w.server.handle(CLIENT_ADDR, &data, NOW + 11).is_empty());
    assert_eq!(w.acted.borrow().len(), 2);
}
