//! The certificate cache of HAM-0029 section 15: fingerprints both ways, "certificate wanted", and every fail-closed path.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use ham_quac::band::{fetch, Band, Dir, CLIENT_ADDR};
use ham_quac::cache::CertCache;
use ham_quac::crypto::{sign, KeyShare};
use ham_quac::peer::Event;
use ham_quac::trust::short_fp;
use ham_quac::wire::{
    hello_packets, parse_hello_part, CertRef, ClientHello, Result_, ServerHello, CLIENT_HELLO,
    SERVER_HELLO,
};

fn ok(w: &mut World, req: &[u8]) -> Band {
    let mut band = Band::new();
    assert_eq!(
        fetch(
            &mut band,
            &mut w.client,
            &mut w.server,
            SERVER_NAME,
            req,
            NOW
        )
        .as_deref(),
        Some(&b"200 ok"[..])
    );
    band
}

fn answer(r: &[Vec<u8>]) -> ServerHello {
    ServerHello::decode(parse_hello_part(&r[0]).unwrap().bytes).unwrap()
}

/// A hello from K1ABC that names `fp` in place of the certificate, signed with `key_of`.
fn fp_hello(w: &World, fp: [u8; 8], key_of: &ham_quac::peer::Identity) -> Vec<Vec<u8>> {
    let mut h = ClientHello {
        callsign: "K1ABC".into(),
        cert: CertRef::Fp(fp),
        key_share: KeyShare::new().public,
        time: NOW as u32,
        server_name: SERVER_NAME.into(),
        server_fp: None,
        manifest_hint: None,
        request: GET.to_vec(),
        signature: [0; 64],
    };
    h.signature = sign(&key_of.key, &h.signing_text());
    let _ = w;
    hello_packets(CLIENT_HELLO, &[], &[7, 7, 7, 7], &h.encode())
}

// Tests [@ANCHOR: quac_cache_admit]
// Tests [@ANCHOR: quac_cache_lookup]
// Tests [@ANCHOR: quac_client_open]
// Tests [@ANCHOR: quac_cache_certcache_store_verified]
// Tests [@ANCHOR: quac_peer_client_emit]
// Tests [@ANCHOR: quac_peer_server_own_cert_for]
#[test]
fn a_second_opening_names_both_certificates_by_fingerprint_and_is_283_bytes() {
    let mut w = world();
    let first = ok(&mut w, GET);
    assert_eq!(
        first.opening_bytes(Dir::Up) + first.opening_bytes(Dir::Down),
        1505
    );
    let second = ok(&mut w, GET);
    assert_eq!(second.opening_bytes(Dir::Up), 151);
    assert_eq!(second.opening_bytes(Dir::Down), 132);
    assert_eq!(second.turnarounds(), 1);
}

#[test]
fn a_fingerprint_that_finds_no_entry_brings_only_certificate_wanted_then_the_large_hello() {
    let mut w = world();
    ok(&mut w, GET);
    // the server lost its cache (a restart)
    w.server = server_of(&w.pki, &w.sid, &w.acted);
    let (_, pk) = w.client.open(SERVER_NAME, POST, NOW);
    let r = w.server.handle(CLIENT_ADDR, &pk[0], NOW);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].len(), 22);
    assert_eq!(answer(&r).result, Result_::CertWanted);
    assert_eq!(
        w.acted.borrow().len(),
        1,
        "only the first request was acted on"
    );
    // end to end: the second turnaround and the large hello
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
    assert_eq!(band.turnarounds(), 2);
}

// Tests [@ANCHOR: quac_cache_lookup]
#[test]
fn an_expired_entry_brings_only_certificate_wanted() {
    let mut w = world_with(NOW - YEAR, NOW + 1000, NOW + YEAR);
    ok(&mut w, GET);
    assert_eq!(w.server.cache_mut().len(), 1);
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW + 2000);
    let r = w.server.handle(CLIENT_ADDR, &pk[0], NOW + 2000);
    assert_eq!(answer(&r).result, Result_::CertWanted);
    assert_eq!(w.server.cache_mut().len(), 0, "the bad entry is removed");
    assert_eq!(w.acted.borrow().len(), 1);
}

// Tests [@ANCHOR: quac_server_add_crl]
// Tests [@ANCHOR: quac_cache_purge]
#[test]
fn an_entry_on_a_newer_revocation_list_is_removed_at_once_and_never_used() {
    let mut w = world();
    ok(&mut w, GET);
    let crl = w.pki.crl(&[100]);
    assert!(w.server.add_crl_pem(&crl, NOW));
    assert_eq!(w.server.cache_mut().len(), 0);
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    assert_eq!(
        answer(&w.server.handle(CLIENT_ADDR, &pk[0], NOW)).result,
        Result_::CertWanted
    );
    // also when the list arrives without the purge: every use judges the entry again
    let mut w = world();
    ok(&mut w, GET);
    let crl = w.pki.crl(&[100]);
    assert!(w.server.trust_mut().add_crl_pem(&crl));
    assert_eq!(w.server.cache_mut().len(), 1);
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    assert_eq!(
        answer(&w.server.handle(CLIENT_ADDR, &pk[0], NOW)).result,
        Result_::CertWanted
    );
    assert_eq!(w.server.cache_mut().len(), 0);
}

// Tests [@ANCHOR: quac_client_add_crl]
#[test]
fn a_revoked_server_entry_on_the_client_leads_to_the_whole_certificate_next_time() {
    let mut w = world();
    ok(&mut w, GET);
    // the server's certificate (serial 200) is revoked: the client drops it from its cache and does not name it
    assert!(w.client.add_crl_pem(&w.pki.crl(&[200]), NOW));
    assert_eq!(w.client.cache_mut().len(), 0);
    let (_, pk) = w.client.open(SERVER_NAME, GET, NOW);
    let h = ClientHello::decode(parse_hello_part(&pk[0]).unwrap().bytes).unwrap();
    assert_eq!(h.server_fp, None);
}

// Tests [@ANCHOR: quac_cache_lookup]
#[test]
fn a_damaged_entry_brings_only_certificate_wanted() {
    let mut w = world();
    let fp = short_fp(&w.cid.chain[0]);
    let mut damaged = w.cid.chain.clone();
    damaged[0][100] ^= 1;
    w.server.cache_mut().plant("K1ABC", fp, damaged);
    let r = w
        .server
        .handle(CLIENT_ADDR, &fp_hello(&w, fp, &w.cid)[0], NOW);
    assert_eq!(answer(&r).result, Result_::CertWanted);
    assert_eq!(w.server.cache_mut().len(), 0);
    assert!(w.acted.borrow().is_empty());
}

#[test]
fn an_entry_whose_key_does_not_verify_the_signature_brings_only_certificate_wanted() {
    let mut w = world();
    ok(&mut w, GET);
    // another certificate of K1ABC with another key signs a hello that names the cached certificate
    let other = w.pki.issue("K1ABC", 101, NOW - YEAR, NOW + YEAR, Some(620));
    let fp = short_fp(&w.cid.chain[0]);
    let r = w
        .server
        .handle(CLIENT_ADDR + 5, &fp_hello(&w, fp, &other)[0], NOW);
    assert_eq!(answer(&r).result, Result_::CertWanted);
    assert_eq!(w.acted.borrow().len(), 1);
}

// Tests [@ANCHOR: quac_cache_admit]
#[test]
fn a_certificate_that_fails_admission_is_not_stored_and_a_poisoned_chain_is_never_used() {
    let w = world();
    let mut cache = CertCache::new(10);
    let trust = w.pki.trust();
    // expired at the verifier's time
    let old = w.pki.issue("K1ABC", 5, NOW - 2 * YEAR, NOW - YEAR, None);
    assert!(cache.admit(&trust, &old.chain, NOW).is_err());
    // signed by another authority (a poisoned chain from a broadcast part or /.ham/cert/)
    let rogue = common::testkit::Pki::new().issue("K1ABC", 6, NOW - YEAR, NOW + YEAR, None);
    assert!(cache.admit(&trust, &rogue.chain, NOW).is_err());
    // revoked
    let mut t2 = w.pki.trust();
    assert!(t2.add_crl_pem(&w.pki.crl(&[100])));
    assert!(cache.admit(&t2, &w.cid.chain, NOW).is_err());
    assert!(cache.is_empty());
    assert!(cache
        .lookup(&trust, "K1ABC", &short_fp(&rogue.chain[0]), NOW)
        .is_none());
    // and a hello with a whole expired chain is dropped and stores nothing
    let mut s = server_of(&w.pki, &w.sid, &w.acted);
    let mut c = ham_quac::peer::Client::new(old, w.pki.trust());
    let (_, pk) = c.open(SERVER_NAME, GET, NOW);
    assert!(s.handle(CLIENT_ADDR, &pk[0], NOW).is_empty());
    assert!(s.cache_mut().is_empty());
}

// Tests [@ANCHOR: quac_cache_lookup]
#[test]
fn a_lookup_never_finds_an_entry_for_a_callsign_other_than_the_one_in_its_certificate() {
    let w = world();
    let trust = w.pki.trust();
    let fp = short_fp(&w.cid.chain[0]);
    let mut cache = CertCache::new(10);
    cache.admit(&trust, &w.cid.chain, NOW).unwrap();
    assert!(
        cache.lookup(&trust, "W1XYZ", &fp, NOW).is_none(),
        "a lookup by another callsign finds nothing"
    );
    assert!(cache.lookup(&trust, "K1ABC", &fp, NOW).is_some());
    // an entry planted under another callsign is not returned either, and is removed
    cache.plant("W9ZZZ", fp, w.cid.chain.clone());
    assert!(cache.lookup(&trust, "W9ZZZ", &fp, NOW).is_none());
    assert_eq!(cache.len(), 1);
}

// Tests [@ANCHOR: quac_cache_admit]
#[test]
fn the_least_recently_used_entry_is_evicted_first() {
    let w = world();
    let trust = w.pki.trust();
    let ids: Vec<_> = (0..3)
        .map(|i| {
            w.pki
                .issue(&format!("K1AB{i}"), 10 + i, NOW - YEAR, NOW + YEAR, None)
        })
        .collect();
    let mut cache = CertCache::new(2);
    cache.admit(&trust, &ids[0].chain, NOW).unwrap();
    cache.admit(&trust, &ids[1].chain, NOW).unwrap();
    assert!(cache
        .lookup(&trust, "K1AB0", &short_fp(&ids[0].chain[0]), NOW)
        .is_some());
    cache.admit(&trust, &ids[2].chain, NOW).unwrap();
    assert_eq!(cache.len(), 2);
    assert!(
        cache
            .lookup(&trust, "K1AB1", &short_fp(&ids[1].chain[0]), NOW)
            .is_none(),
        "the unused one went"
    );
    assert!(cache
        .lookup(&trust, "K1AB0", &short_fp(&ids[0].chain[0]), NOW)
        .is_some());
    assert!(cache
        .lookup(&trust, "K1AB2", &short_fp(&ids[2].chain[0]), NOW)
        .is_some());
}

// Tests [@ANCHOR: quac_client_on_packet]
#[test]
fn a_forged_certificate_wanted_followed_by_the_large_hello_does_not_make_the_server_act_twice() {
    let mut w = world();
    ok(&mut w, GET);
    let (mut p, pk) = w.client.open(SERVER_NAME, POST, NOW);
    let first = w.server.handle(CLIENT_ADDR, &pk[0], NOW);
    assert_eq!(w.acted.borrow().len(), 2, "the POST was acted on once");
    // anyone who heard the hello knows its identifier and can forge the unsigned answer
    let id = parse_hello_part(&pk[0]).unwrap().src.to_vec();
    let forged = hello_packets(
        SERVER_HELLO,
        &id,
        &[],
        &ServerHello::cert_wanted("W1XYZ").encode(),
    );
    let Event::Resend(big) = w.client.on_packet(&mut p, &forged[0], NOW) else {
        panic!("no larger hello")
    };
    let again = w.server.handle(CLIENT_ADDR, &big[0], NOW);
    assert_eq!(
        w.acted.borrow().len(),
        2,
        "the key share is remembered: no second action"
    );
    assert_eq!(again, first, "the stored flight is sent again");
    // the client still takes the answer to its first hello
    assert!(matches!(
        w.client.on_packet(&mut p, &again[0], NOW),
        Event::Established(_)
    ));
}

#[test]
fn a_renewed_certificate_costs_the_large_hello_once_and_then_fills_the_cache() {
    let mut w = world();
    ok(&mut w, GET);
    let renewed = w.pki.issue("K1ABC", 150, NOW - YEAR, NOW + YEAR, Some(620));
    w.client = ham_quac::peer::Client::new(renewed, w.pki.trust());
    let first = ok(&mut w, GET);
    assert_eq!(
        first.opening_bytes(Dir::Up),
        758,
        "the whole certificate of a client the server has not seen"
    );
    let second = ok(&mut w, GET);
    assert_eq!(second.opening_bytes(Dir::Up), 151);
    assert_eq!(
        w.server.cache_mut().len(),
        2,
        "the old entry stays until it expires or is evicted"
    );
}
