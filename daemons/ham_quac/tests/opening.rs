//! The opening exchange of HAM-0029 on the simulated band: sizes, replay rules and every fail-closed path of sections 3 to 6.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use ham_quac::band::{fetch, Band, Dir, CLIENT_ADDR};
use ham_quac::peer::{Event, TIME_WINDOW};
use ham_quac::wire::{
    hello_packets, parse_hello_part, Channel, ClientHello, Frame, Reassembly, Result_, ServerHello,
    CLIENT_HELLO, SERVER_HELLO,
};

// Tests [@ANCHOR: quac_fetch]
// Tests [@ANCHOR: quac_band_opening_bytes]
// Tests [@ANCHOR: quac_client_open]
// Tests [@ANCHOR: quac_server_handle]
// Tests [@ANCHOR: quac_band_send]
// Tests [@ANCHOR: quac_sign]
// Tests [@ANCHOR: quac_band_band_turnarounds]
// Tests [@ANCHOR: quac_crypto_keyshare_new]
// Tests [@ANCHOR: quac_crypto_keyshare_shared]
// Tests [@ANCHOR: quac_crypto_hmac]
// Tests [@ANCHOR: quac_crypto_random]
// Tests [@ANCHOR: quac_peer_server_accept]
// Tests [@ANCHOR: quac_peer_server_on_client_hello]
// Tests [@ANCHOR: quac_trust_callsign]
// Tests [@ANCHOR: quac_trust_short_fp]
// Tests [@ANCHOR: quac_wire_clienthello_signed_bytes]
// Tests [@ANCHOR: quac_wire_clienthello_signing_text]
// Tests [@ANCHOR: quac_wire_reader_array]
// Tests [@ANCHOR: quac_wire_reader_take]
// Tests [@ANCHOR: quac_wire_reader_varint]
// Tests [@ANCHOR: quac_wire_reassembly_add]
// Tests [@ANCHOR: quac_wire_serverhello_signed_bytes]
// Tests [@ANCHOR: quac_wire_serverhello_signing_text]
// Tests [@ANCHOR: quac_wire_get_cert]
// Tests [@ANCHOR: quac_wire_get_frame]
// Tests [@ANCHOR: quac_wire_parse_hello_part]
// Tests [@ANCHOR: quac_wire_put_cert]
// Tests [@ANCHOR: quac_wire_put_frame]
// Tests [@ANCHOR: quac_wire_put_varint]
// Tests [@ANCHOR: quac_wire_sig_prefix]
#[test]
fn the_full_opening_is_1505_bytes_and_one_turnaround() {
    let mut w = world();
    let mut band = Band::new();
    let got = fetch(
        &mut band,
        &mut w.client,
        &mut w.server,
        SERVER_NAME,
        GET,
        NOW,
    );
    assert_eq!(got.as_deref(), Some(&b"200 ok"[..]));
    assert_eq!(band.opening_bytes(Dir::Up), 758);
    assert_eq!(band.opening_bytes(Dir::Down), 747);
    assert_eq!(band.turnarounds(), 1);
    assert_eq!(w.acted.borrow().len(), 1);
}

// Tests [@ANCHOR: quac_client_hello_encode]
// Tests [@ANCHOR: quac_client_hello_decode]
#[test]
fn a_client_hello_round_trips_and_a_set_reserved_flag_bit_drops_it() {
    let mut w = world();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let part = parse_hello_part(&pk[0]).unwrap();
    let ch = ClientHello::decode(part.bytes).unwrap();
    assert_eq!(ch.encode(), part.bytes);
    assert_eq!(ch.callsign, "K1ABC");
    let mut bad = part.bytes.to_vec();
    bad[6] |= 8; // the flags byte follows the 1-byte length and 5 bytes of callsign
    assert!(ClientHello::decode(&bad).is_none());
    assert!(ClientHello::decode(&part.bytes[..part.bytes.len() - 1]).is_none());
}

// Tests [@ANCHOR: quac_server_hello_encode]
// Tests [@ANCHOR: quac_server_hello_decode]
#[test]
fn a_certificate_wanted_answer_is_22_bytes_and_unsigned() {
    let sh = ServerHello::cert_wanted("W1XYZ");
    let b = sh.encode();
    assert_eq!(ServerHello::decode(&b), Some(sh.clone()));
    assert_eq!(
        hello_packets(SERVER_HELLO, &[1, 2, 3, 4], &[], &b)[0].len(),
        22
    );
    assert_eq!(sh.result, Result_::CertWanted);
}

// Tests [@ANCHOR: quac_hello_packets]
#[test]
fn a_hello_split_over_packets_arrives_whole_in_any_order() {
    let body: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    let pk = hello_packets(CLIENT_HELLO, &[], &[9, 9, 9, 9], &body);
    assert_eq!(pk.len(), 3);
    assert!(pk.iter().all(|p| p.len() <= 1200));
    let mut r = Reassembly::default();
    let mut done = None;
    for i in [2usize, 0, 1] {
        done = r.add(&parse_hello_part(&pk[i]).unwrap());
    }
    assert_eq!(done, Some(body));
}

// Tests [@ANCHOR: quac_channel_seal]
// Tests [@ANCHOR: quac_channel_open]
// Tests [@ANCHOR: quac_tag8]
#[test]
fn packets_with_a_wrong_tag_a_repeated_number_or_the_wrong_direction_are_dropped_silently() {
    let (a, b) = ([1u8; 32], [2u8; 32]);
    let id = [7u8; 4];
    let mut tx = Channel::client(a, b, id);
    let mut rx = Channel::server(b, a, id);
    let p = tx.seal(&[Frame::Ping]);
    assert_eq!(rx.open(&p), Ok((true, vec![Frame::Ping])));
    // the same number again
    assert!(rx.open(&p).is_err());
    // a changed byte
    let mut bad = tx.seal(&[Frame::Ping]);
    bad[9] ^= 1;
    assert!(rx.open(&bad).is_err());
    // a packet sent back to its own sender (the two directions have different keys)
    let own = tx.seal(&[Frame::Ping]);
    assert!(tx.open(&own).is_err());
    // an unknown frame under a correct tag is a fault, not a silent drop
    let mut fault = vec![0x42, 7, 7, 7, 7, 0, 0, 0, 9, 0x7f];
    fault.extend_from_slice(&ham_quac::crypto::tag8(&a, &[&fault]));
    assert_eq!(rx.open(&fault), Err(ham_quac::wire::Drop_::Fault));
    // a number more than 1024 below the highest accepted
    let mut hi = Channel::client(a, b, id);
    for _ in 0..1030 {
        hi.seal(&[Frame::Ping]);
    }
    assert!(rx.open(&hi.seal(&[Frame::Ping])).is_ok());
    let mut lo = Channel::client(a, b, id);
    assert!(rx.open(&lo.seal(&[Frame::Ping])).is_err());
}

// Tests [@ANCHOR: quac_server_client_hello]
#[test]
fn a_replayed_hello_brings_the_stored_flight_at_most_4_times_and_never_a_second_action() {
    let mut w = world();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let first = w.server.handle(CLIENT_ADDR, &pk[0], NOW);
    assert!(!first.is_empty());
    assert_eq!(w.acted.borrow().len(), 1);
    for _ in 0..4 {
        assert_eq!(w.server.handle(CLIENT_ADDR, &pk[0], NOW), first);
    }
    assert!(w.server.handle(CLIENT_ADDR, &pk[0], NOW).is_empty());
    assert_eq!(w.acted.borrow().len(), 1);
}

// Tests [@ANCHOR: quac_server_client_hello]
#[test]
fn a_replayed_hello_from_another_address_brings_at_most_three_times_its_size() {
    let mut w = world();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let size: usize = pk.iter().map(Vec::len).sum();
    w.server.handle(CLIENT_ADDR, &pk[0], NOW);
    let other = w.server.handle(77, &pk[0], NOW);
    assert!(other.iter().map(Vec::len).sum::<usize>() <= 3 * size);
    assert_eq!(w.acted.borrow().len(), 1);
}

// Tests [@ANCHOR: quac_server_client_hello]
// Tests [@ANCHOR: quac_is_idempotent]
#[test]
fn a_replayed_hello_is_not_retransmitted_once_a_packet_with_a_correct_tag_arrived() {
    let mut w = world();
    let (mut p, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let flight = w.server.handle(CLIENT_ADDR, &pk[0], NOW);
    let Event::Established(mut conn) = w.client.on_packet(&mut p, &flight[0], NOW) else {
        panic!("not established")
    };
    let req = conn.send_request(GET).1.remove(0);
    assert!(!w.server.handle(CLIENT_ADDR, &req, NOW).is_empty());
    assert!(w.server.handle(CLIENT_ADDR, &pk[0], NOW).is_empty());
}

// Tests [@ANCHOR: quac_server_client_hello]
#[test]
fn a_non_idempotent_request_in_a_hello_is_acted_on_only_with_a_good_time_and_a_server_that_has_run_two_windows(
) {
    // (client time, server time, server clock, expected acted)
    let cases: [(u64, u64, bool, bool); 5] = [
        (NOW, NOW, true, true),
        (NOW - TIME_WINDOW - 1, NOW, true, false), // outside the window
        (NOW, NOW, false, false),                  // server with no clock
        (NOW, NOW - 86400 + 599, true, false),     // server up for less than two windows
        (0, NOW, true, false),                     // client time zero
    ];
    for (i, (ct, st, clock, want)) in cases.into_iter().enumerate() {
        let mut w = world();
        w.server.has_clock = clock;
        if ct == 0 {
            w.client.has_clock = false;
        }
        let mut band = Band::new();
        let (mut p, pk) = w.client.open(SERVER_NAME, POST, ct);
        let flight = w.server.handle(CLIENT_ADDR, &pk[0], st);
        let sh = ServerHello::decode(parse_hello_part(&flight[0]).unwrap().bytes).unwrap();
        assert_eq!(
            sh.result,
            if want {
                Result_::Accepted
            } else {
                Result_::NotActed
            },
            "case {i}"
        );
        assert_eq!(w.acted.borrow().len(), usize::from(want), "case {i}");
        if !want {
            // the client sends the request again as an ordinary stream, and the server acts once
            let got = fetch(
                &mut band,
                &mut w.client,
                &mut w.server,
                SERVER_NAME,
                POST,
                st,
            );
            assert_eq!(got.as_deref(), Some(&b"200 ok"[..]), "case {i}");
            let _ = &mut p;
        }
    }
}

// Tests [@ANCHOR: quac_trust_verify]
// Tests [@ANCHOR: quac_server_client_hello]
#[test]
fn a_hello_under_a_certificate_expired_at_the_verifiers_time_is_dropped_whatever_time_the_signer_wrote(
) {
    let mut w = world_with(NOW - YEAR, NOW + 1000, NOW + YEAR);
    // the client's clock says NOW; the server's says the certificate is a day past its end
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    assert!(w
        .server
        .handle(CLIENT_ADDR, &pk[0], NOW + 1000 + 86400)
        .is_empty());
    assert!(w.acted.borrow().is_empty());
    assert_eq!(w.server.connections(CLIENT_ADDR), 0);
}

// Tests [@ANCHOR: quac_trust_add_crl]
// Tests [@ANCHOR: quac_trust_status_ok]
#[test]
fn a_revoked_certificate_is_dropped_and_a_list_the_authority_did_not_sign_is_ignored() {
    let mut w = world();
    let other = common::testkit::Pki::new();
    assert!(!w.server.trust_mut().add_crl_pem(&other.crl(&[100])));
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    assert!(!w.server.handle(CLIENT_ADDR, &pk[0], NOW).is_empty());
    let crl = w.pki.crl(&[100]);
    assert!(w.server.trust_mut().add_crl_pem(&crl));
    let (_, pk2) = w.client.open(SERVER_NAME, GET, NOW);
    assert!(w.server.handle(CLIENT_ADDR + 1, &pk2[0], NOW).is_empty());
}

// Tests [@ANCHOR: quac_server_client_hello]
#[test]
fn a_changed_hello_a_wrong_callsign_and_a_wrong_server_name_do_not_open_a_connection_for_service() {
    let mut w = world();
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let part = parse_hello_part(&pk[0]).unwrap();
    // a changed byte in the request breaks the signature: dropped, nothing stored
    let mut body = part.bytes.to_vec();
    let n = body.len();
    body[n - 70] ^= 1;
    let pk2 = hello_packets(CLIENT_HELLO, &[], part.src, &body);
    assert!(w.server.handle(CLIENT_ADDR, &pk2[0], NOW).is_empty());
    // a name the server does not serve: refused with result 3 and no connection
    let (_, pk3) = w.client.open("other.ham", GET, NOW);
    let r = w.server.handle(CLIENT_ADDR, &pk3[0], NOW);
    let sh = ServerHello::decode(parse_hello_part(&r[0]).unwrap().bytes).unwrap();
    assert_eq!(sh.result, Result_::Refused);
    assert_eq!(w.server.connections(CLIENT_ADDR), 0);
    assert!(w.acted.borrow().is_empty());
}

// Tests [@ANCHOR: quac_client_on_packet]
// Tests [@ANCHOR: quac_client_conn_on_data]
// Tests [@ANCHOR: quac_client_conn_send_request]
// Tests [@ANCHOR: quac_server_on_data]
#[test]
fn a_server_hello_that_fails_a_check_is_dropped_and_the_client_goes_on_waiting() {
    let mut w = world();
    let (mut p, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let flight = w.server.handle(CLIENT_ADDR, &pk[0], NOW);
    // a server hello answering another hello identifier
    let mut wrong_id = flight[0].clone();
    wrong_id[6] ^= 1;
    assert!(matches!(
        w.client.on_packet(&mut p, &wrong_id, NOW),
        Event::Nothing
    ));
    // a changed byte in the signature
    let mut bad = flight[0].clone();
    let n = bad.len();
    bad[n - 3] ^= 1;
    assert!(matches!(
        w.client.on_packet(&mut p, &bad, NOW),
        Event::Nothing
    ));
    // the server's certificate has expired at the client's time
    assert!(matches!(
        w.client.on_packet(&mut p, &flight[0], NOW + 2 * YEAR),
        Event::Nothing
    ));
    assert!(matches!(
        w.client.on_packet(&mut p, &flight[0], NOW),
        Event::Established(_)
    ));
}
