#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Arithmetic at the top of the u64 range must not overflow.
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};

const NOW: u64 = 1_800_000_000;

fn key(n: u8) -> SigningKey {
    SigningKey::from_slice(&[n; 32]).unwrap()
}

fn signer(k: &SigningKey, serial: u8, not_before: u64) -> Signer {
    Signer {
        serial: vec![serial],
        not_before,
        not_after: NOW * 2,
        public_key: k.verifying_key().to_sec1_point(false).as_bytes().to_vec(),
        callsign: String::new(),
    }
}

fn msg_at(
    k: &SigningKey,
    seq: u64,
    issued_at: u64,
    format: u8,
    payload: Vec<u8>,
    whole: &[u8],
) -> Message {
    let mut m = Message {
        channel: channel_id("hams.com", "crl-identity"),
        namespace: "hams.com".into(),
        name: "crl-identity".into(),
        seq,
        issued_at,
        pub_call: "K6BP".into(),
        file_sha256: sha256(whole),
        delta_format: format,
        cert_fingerprint: [9; 32],
        payload,
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = k.sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

fn msg(k: &SigningKey, seq: u64, format: u8, payload: Vec<u8>, whole: &[u8]) -> Message {
    msg_at(k, seq, NOW, format, payload, whole)
}

fn patch(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut c = zstd::bulk::Compressor::with_dictionary(19, old).unwrap();
    c.long_distance_matching(true).unwrap();
    c.window_log(23).unwrap();
    c.compress(new).unwrap()
}

// Tests [@ANCHOR: hams_net_bcast_receive]
#[test]
fn a_held_seq_at_the_top_of_the_range_does_not_panic() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let old = vec![1u8; 100];
    let m = msg(&k, 5, FORMAT_ZSTD, patch(&old, &old), &old);
    let held = Held {
        seq: u64::MAX,
        bytes: &old,
    };
    assert_eq!(
        receive(&m, &s, Some(NOW), &mut SeqTable::default(), Some(&held)),
        Action::Fetch
    );
}

// Tests [@ANCHOR: hams_net_bcast_verify_envelope]
#[test]
fn a_clock_at_the_end_of_u64_does_not_overflow() {
    let k = key(1);
    let m = msg(&k, 1, FORMAT_WHOLE, vec![], b"x");
    assert_eq!(
        verify_envelope(&m, &signer(&k, 1, 100), Some(u64::MAX)),
        Ok(())
    );
}
