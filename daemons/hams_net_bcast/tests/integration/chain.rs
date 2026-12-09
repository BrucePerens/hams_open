// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A message may present the signer's certificate chain, so a receiver needs no earlier fetch (Bruce 2026-12-09). The wire form is the old one
//! plus an optional trailing chain.
use hams_net_bcast::*;

fn msg(chain: Vec<Vec<u8>>) -> Message {
    let fingerprint = chain.first().map_or([9; 32], |c| sha256(c));
    Message {
        channel: channel_id("K6BP", "hamlink-route"),
        namespace: "K6BP".into(),
        name: "hamlink-route".into(),
        seq: 7,
        issued_at: 1_800_000_000,
        pub_call: "K6BP".into(),
        file_sha256: sha256(b"file"),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: fingerprint,
        payload: b"file".to_vec(),
        signature: vec![0x30, 0x06, 2, 1, 1, 2, 1, 1],
        chain,
    }
}

// Tests [@ANCHOR: hams_net_bcast_encode]
// Tests [@ANCHOR: hams_net_bcast_decode]
#[test]
fn a_chain_round_trips_and_a_message_without_one_is_the_old_bytes() {
    let plain = msg(vec![]);
    let bytes = encode(&plain);
    assert_eq!(decode(&bytes), Some(plain.clone()));
    let with = msg(vec![vec![1; 500], vec![2; 600]]);
    let wire = encode(&with);
    assert_eq!(decode(&wire), Some(with));
    // the chain follows the payload and nothing before it changed
    assert_eq!(wire.len(), bytes.len() + 1 + 2 + 500 + 2 + 600);
}

// Tests [@ANCHOR: hams_net_bcast_decode]
#[test]
fn a_malformed_or_oversized_chain_is_refused() {
    let good = encode(&msg(vec![vec![1; 100]]));
    let base = encode(&msg(vec![])).len();
    // truncated anywhere inside the chain
    for cut in base..good.len() {
        assert_eq!(
            decode(&good[..cut]).map(|m| m.chain.len()),
            if cut == base { Some(0) } else { None },
            "cut at {cut}"
        );
    }
    // trailing byte after the chain
    let mut extra = good.clone();
    extra.push(0);
    assert_eq!(decode(&extra), None);
    // zero count, count above the limit, empty certificate, too many bytes
    let mut zero = encode(&msg(vec![]));
    zero.push(0);
    assert_eq!(decode(&zero), None);
    let many = msg((0..=MAX_CHAIN).map(|i| vec![i as u8 + 1; 10]).collect());
    assert_eq!(decode(&encode(&many)), None);
    let empty = msg(vec![vec![1; 10], vec![]]);
    assert_eq!(decode(&encode(&empty)), None);
    let big = msg(vec![
        vec![1; MAX_CHAIN_BYTES / 2 + 1],
        vec![2; MAX_CHAIN_BYTES / 2],
    ]);
    assert_eq!(decode(&encode(&big)), None);
    let limit = msg(vec![
        vec![1; MAX_CHAIN_BYTES / 2],
        vec![2; MAX_CHAIN_BYTES / 2],
    ]);
    assert_eq!(decode(&encode(&limit)).map(|m| m.chain.len()), Some(2));
}

// Tests [@ANCHOR: hams_net_bcast_signer_certificate]
#[test]
fn the_presented_signer_certificate_counts_only_when_it_matches_the_fingerprint() {
    let cert = vec![5u8; 300];
    let m = msg(vec![cert.clone(), vec![6; 300]]);
    assert_eq!(signer_certificate(&m), Some(cert.as_slice()));
    // another certificate in front of the signer's, or a changed fingerprint: not the signer
    let mut swapped = m.clone();
    swapped.chain.reverse();
    assert_eq!(signer_certificate(&swapped), None);
    let mut other = m.clone();
    other.cert_fingerprint[0] ^= 1;
    assert_eq!(signer_certificate(&other), None);
    assert_eq!(signer_certificate(&msg(vec![])), None);
}

// Tests [@ANCHOR: hams_net_bcast_signing_bytes]
#[test]
fn the_chain_is_not_part_of_the_signed_bytes() {
    let a = msg(vec![vec![1; 100]]);
    let mut b = a.clone();
    b.chain.push(vec![2; 50]);
    assert_eq!(signing_bytes(&a), signing_bytes(&b));
}
