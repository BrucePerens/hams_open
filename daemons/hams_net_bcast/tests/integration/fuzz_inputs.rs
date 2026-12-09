// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Property tests standing in for fuzzing the untrusted-byte entry points of the broadcast crate: the wire decoder, the zstd
//! delta applier (also a decompression bomb), the hosts-file parser, the merge of channels and both route readers. Random and
//! truncated input must never panic and never allocate beyond the documented caps. Bounded for CI (64 cases);
//! a long run: `PROPTEST_CASES=200000 cargo test --test integration fuzz_inputs::`.
use hams_net_bcast::*;
use proptest::prelude::*;

fn config() -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64);
    ProptestConfig {
        cases,
        ..ProptestConfig::default()
    }
}

fn sample_message(payload: Vec<u8>, sig: Vec<u8>) -> Message {
    Message {
        channel: [7; 16],
        namespace: "hams.com".into(),
        name: "hosts".into(),
        seq: 5,
        issued_at: 1_800_000_000,
        pub_call: "W1AW".into(),
        file_sha256: [9; 32],
        delta_format: 1,
        cert_fingerprint: [3; 32],
        payload,
        signature: sig,
        chain: Vec::new(),
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn decode_survives_any_bytes(b in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = decode(&b);
    }

    #[test]
    fn decode_survives_every_truncation_and_roundtrips(
        payload in proptest::collection::vec(any::<u8>(), 0..300),
        sig in proptest::collection::vec(any::<u8>(), 0..80),
    ) {
        let m = sample_message(payload, sig);
        let wire = encode(&m);
        prop_assert_eq!(decode(&wire).map(|d| d.payload), Some(m.payload.clone()));
        for n in 0..wire.len() {
            prop_assert!(decode(&wire[..n]).is_none());
        }
    }

    // Tests [@ANCHOR: hams_net_bcast_decode]
    #[test]
    fn decode_survives_any_chain_tail_and_keeps_the_caps(tail in proptest::collection::vec(any::<u8>(), 0..6000)) {
        let mut wire = encode(&sample_message(b"p".to_vec(), vec![1, 2]));
        wire.extend_from_slice(&tail);
        if let Some(m) = decode(&wire) {
            prop_assert!(!m.chain.is_empty() || tail.is_empty());
            prop_assert!(m.chain.len() <= MAX_CHAIN);
            prop_assert!(m.chain.iter().map(Vec::len).sum::<usize>() <= MAX_CHAIN_BYTES);
            prop_assert!(m.chain.iter().all(|c| !c.is_empty()));
            prop_assert_eq!(encode(&m), wire);
        }
    }

    // Tests [@ANCHOR: hams_net_bcast_decode]
    // Tests [@ANCHOR: hams_net_bcast_signer_certificate]
    #[test]
    fn a_chain_round_trips_truncates_to_nothing_and_only_the_matching_first_certificate_counts(
        chain in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 1..200), 1..=MAX_CHAIN),
        other in proptest::collection::vec(any::<u8>(), 1..200),
    ) {
        let mut m = sample_message(Vec::new(), vec![1]);
        m.chain = chain.clone();
        m.cert_fingerprint = sha256(&chain[0]);
        let wire = encode(&m);
        let base = encode(&sample_message(Vec::new(), vec![1])).len();
        prop_assert_eq!(decode(&wire), Some(m.clone()));
        prop_assert_eq!(signer_certificate(&m), Some(chain[0].as_slice()));
        for n in base + 1..wire.len() {
            prop_assert!(decode(&wire[..n]).is_none());
        }
        // a first certificate that is not the signer's (or a signer sent later in the chain) is never returned
        if other != chain[0] {
            let mut wrong = m.clone();
            wrong.chain[0] = other.clone();
            prop_assert!(signer_certificate(&wrong).is_none());
            let mut later = m.clone();
            later.chain.insert(0, other.clone());
            prop_assert!(signer_certificate(&later).is_none());
        }
        // a message with no chain presents nothing
        m.chain.clear();
        prop_assert!(signer_certificate(&m).is_none());
    }

    #[test]
    fn decode_refuses_a_huge_declared_payload(tail in proptest::collection::vec(any::<u8>(), 0..64)) {
        let mut wire = encode(&sample_message(Vec::new(), Vec::new()));
        let at = wire.len() - 4;
        wire.truncate(at);
        wire.extend_from_slice(&u32::MAX.to_be_bytes());
        wire.extend_from_slice(&tail);
        prop_assert!(decode(&wire).is_none());
    }

    #[test]
    fn apply_delta_survives_any_patch_and_base(
        old in proptest::collection::vec(any::<u8>(), 0..2048),
        patch in proptest::collection::vec(any::<u8>(), 0..2048),
    ) {
        if let Some(out) = apply_delta(&old, &patch) {
            prop_assert!(out.len() <= MAX_FILE);
        }
    }

    #[test]
    fn apply_delta_survives_truncated_and_flipped_real_patches(
        old in proptest::collection::vec(any::<u8>(), 1..4096),
        new in proptest::collection::vec(any::<u8>(), 1..4096),
        cut in 0usize..4200, flip in 0usize..4200, bit in 0u8..8,
    ) {
        let mut enc = zstd::bulk::Compressor::with_dictionary(3, &old).unwrap();
        let patch = enc.compress(&new).unwrap();
        prop_assert_eq!(apply_delta(&old, &patch), Some(new.clone()));
        let _ = apply_delta(&old, &patch[..cut.min(patch.len())]);
        let mut bad = patch.clone();
        let i = flip % bad.len();
        bad[i] ^= 1 << bit;
        if let Some(out) = apply_delta(&old, &bad) {
            prop_assert!(out.len() <= MAX_FILE);
        }
    }

    #[test]
    fn hosts_and_merge_survive_any_bytes(
        b in proptest::collection::vec(any::<u8>(), 0..1024),
        text in "[a-z0-9.:\\- \\t\\r\\n#]{0,400}",
        owner in prop_oneof![Just(None), "[A-Za-z0-9/]{0,10}".prop_map(Some)],
    ) {
        let _ = hosts::parse(&b, owner.as_deref());
        let p = hosts::parse(text.as_bytes(), owner.as_deref());
        let _ = hosts::canonical(&p.entries);
        let (entries, _) = store::merged(&[
            ("hams.com/hosts".to_string(), b.clone()),
            ("w1aw/hosts".to_string(), text.into_bytes()),
        ]);
        let _ = hosts::canonical(&entries);
    }

    #[test]
    fn route_readers_survive_any_text(text in ".{0,600}", lines in proptest::collection::vec("[a-z0-9 ./:]{0,80}", 0..20)) {
        let _ = rank::parse_routes(&text);
        let _ = kernel::parse_routes(&text);
        let joined = lines.join("\n");
        let _ = rank::parse_routes(&joined);
        let _ = kernel::parse_routes(&joined);
    }
}

/// A zstd frame that expands to far more than `MAX_FILE` must be cut off, not buffered.
#[test]
fn apply_delta_refuses_a_decompression_bomb() {
    let zeros = vec![0u8; 64 << 20];
    let bomb = zstd::bulk::compress(&zeros, 19).unwrap();
    assert!(bomb.len() < MAX_PAYLOAD);
    assert!(apply_delta(&[], &bomb).is_none());
}
