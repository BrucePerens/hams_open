#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Reliable-broadcast error paths and boundaries: truncated and oversized wire messages, bad signatures and keys, clock and
//! certificate-window edges, sequence gaps, replays and extreme seq values, file-size limits.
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

// Tests [@ANCHOR: hams_net_bcast_decode]
// Tests [@ANCHOR: hams_net_bcast_cursor]
// Tests [@ANCHOR: hams_net_bcast_cursor_take]
// Tests [@ANCHOR: hams_net_bcast_cursor_arr]
// Tests [@ANCHOR: hams_net_bcast_cursor_u16]
// Tests [@ANCHOR: hams_net_bcast_cursor_string]
#[test]
fn every_truncation_of_a_message_is_rejected_and_the_whole_decodes() {
    let k = key(1);
    let m = msg(&k, 3, FORMAT_WHOLE, vec![7; 50], &[7; 50]);
    let w = encode(&m);
    assert_eq!(decode(&w), Some(m));
    for n in 0..w.len() {
        assert_eq!(decode(&w[..n]), None, "prefix of {n} bytes");
    }
}

#[test]
fn trailing_bytes_and_lying_lengths_are_rejected() {
    let k = key(1);
    let m = msg(&k, 3, FORMAT_WHOLE, vec![7; 50], &[7; 50]);
    let w = encode(&m);
    let mut extra = w.clone();
    extra.push(0);
    assert_eq!(decode(&extra), None);
    // the payload length is the 4 bytes before the payload: claim one more byte than is there
    let at = w.len() - 50 - 4;
    let mut longer = w.clone();
    longer[at..at + 4].copy_from_slice(&51u32.to_be_bytes());
    assert_eq!(decode(&longer), None);
    // a 4 GiB length does not allocate or panic
    let mut huge = w.clone();
    huge[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(decode(&huge), None);
    // a string length running past the end
    let mut s = w.clone();
    s[16..18].copy_from_slice(&u16::MAX.to_be_bytes());
    assert_eq!(decode(&s), None);
}

#[test]
fn invalid_utf8_in_a_string_is_rejected() {
    let k = key(1);
    let m = msg(&k, 3, FORMAT_WHOLE, vec![], b"");
    let mut w = encode(&m);
    w[18] = 0xff; // first byte of the namespace "hams.com"
    assert_eq!(decode(&w), None);
}

#[test]
fn payload_limit_is_exactly_max_payload() {
    let k = key(1);
    let ok = msg(&k, 1, FORMAT_WHOLE, vec![1; MAX_PAYLOAD], b"x");
    assert_eq!(decode(&encode(&ok)).unwrap().payload.len(), MAX_PAYLOAD);
    let over = msg(&k, 1, FORMAT_WHOLE, vec![1; MAX_PAYLOAD + 1], b"x");
    assert_eq!(decode(&encode(&over)), None);
}

// Tests [@ANCHOR: hams_net_bcast_verify_envelope]
#[test]
fn unusable_keys_and_signatures_are_bad_signature_not_a_panic() {
    let k = key(1);
    let m = msg(&k, 1, FORMAT_WHOLE, vec![], b"x");
    let mut s = signer(&k, 1, 100);
    for pk in [
        vec![],
        vec![4; 65],
        vec![2; 33],
        s.public_key[..64].to_vec(),
    ] {
        s.public_key = pk;
        assert_eq!(
            verify_envelope(&m, &s, Some(NOW)),
            Err(Reject::BadSignature)
        );
    }
    let good = signer(&k, 1, 100);
    for sig in [
        vec![],
        vec![0x30, 0x00],
        vec![0; 70],
        m.signature[..m.signature.len() - 1].to_vec(),
    ] {
        let mut f = m.clone();
        f.signature = sig;
        assert_eq!(
            verify_envelope(&f, &good, Some(NOW)),
            Err(Reject::BadSignature)
        );
    }
    // flipping any single signed field breaks the signature
    let mut f = m.clone();
    f.seq += 1;
    assert_eq!(
        verify_envelope(&f, &good, Some(NOW)),
        Err(Reject::BadSignature)
    );
    let mut f = m.clone();
    f.issued_at += 1;
    assert_eq!(
        verify_envelope(&f, &good, Some(NOW)),
        Err(Reject::BadSignature)
    );
    let mut f = m.clone();
    f.pub_call = "N0CALL".into();
    assert_eq!(
        verify_envelope(&f, &good, Some(NOW)),
        Err(Reject::BadSignature)
    );
    let mut f = m.clone();
    f.delta_format = 1;
    assert_eq!(
        verify_envelope(&f, &good, Some(NOW)),
        Err(Reject::BadSignature)
    );
    let mut f = m.clone();
    f.cert_fingerprint[0] ^= 1;
    assert_eq!(
        verify_envelope(&f, &good, Some(NOW)),
        Err(Reject::BadSignature)
    );
    let mut f = m.clone();
    f.file_sha256[0] ^= 1;
    assert_eq!(
        verify_envelope(&f, &good, Some(NOW)),
        Err(Reject::BadSignature)
    );
}

#[test]
fn signature_is_checked_before_the_channel_and_clock() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let mut m = msg_at(&k, 1, NOW * 3, FORMAT_WHOLE, vec![], b"x");
    m.name = "other".into();
    m.signature = vec![1, 2, 3];
    assert_eq!(
        verify_envelope(&m, &s, Some(NOW)),
        Err(Reject::BadSignature)
    );
}

#[test]
fn certificate_window_and_clock_edges() {
    let k = key(1);
    let m = msg(&k, 1, FORMAT_WHOLE, vec![], b"x");
    let mut s = signer(&k, 1, NOW);
    assert_eq!(
        verify_envelope(&m, &s, Some(NOW)),
        Ok(()),
        "notBefore == issued_at is valid"
    );
    s.not_before = 0;
    s.not_after = NOW;
    assert_eq!(
        verify_envelope(&m, &s, Some(NOW)),
        Ok(()),
        "notAfter == issued_at is valid"
    );
    s.not_after = NOW - 1;
    assert_eq!(
        verify_envelope(&m, &s, Some(NOW)),
        Err(Reject::CertNotValid)
    );
    let s = signer(&k, 1, 100);
    assert_eq!(
        verify_envelope(&m, &s, Some(NOW - MAX_AHEAD)),
        Ok(()),
        "exactly 24 h ahead is accepted"
    );
}

#[test]
fn replayed_and_old_seq_are_dropped_by_receive_and_a_forgery_does_not_consume_a_seq() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let mut seqs = SeqTable::default();
    let m = msg(&k, 5, FORMAT_WHOLE, b"abc".to_vec(), b"abc");
    assert_eq!(
        receive(&m, &s, Some(NOW), &mut seqs, None),
        Action::Store(b"abc".to_vec())
    );
    assert_eq!(
        receive(&m, &s, Some(NOW), &mut seqs, None),
        Action::Drop(Reject::Replay)
    );
    let older = msg(&k, 4, FORMAT_WHOLE, b"abc".to_vec(), b"abc");
    assert_eq!(
        receive(&older, &s, Some(NOW), &mut seqs, None),
        Action::Drop(Reject::Replay)
    );
    // a message from the future is dropped without raising the stored seq
    let future = msg_at(
        &k,
        9,
        NOW + MAX_AHEAD + 1,
        FORMAT_WHOLE,
        b"abc".to_vec(),
        b"abc",
    );
    assert_eq!(
        receive(&future, &s, Some(NOW), &mut seqs, None),
        Action::Drop(Reject::FromTheFuture)
    );
    let next = msg(&k, 6, FORMAT_WHOLE, b"abc".to_vec(), b"abc");
    assert_eq!(
        receive(&next, &s, Some(NOW), &mut seqs, None),
        Action::Store(b"abc".to_vec())
    );
    // a second channel has its own counter
    let mut other = msg(&k, 1, FORMAT_WHOLE, b"abc".to_vec(), b"abc");
    other.name = "crl-x".into();
    other.channel = channel_id("hams.com", "crl-x");
    let sig: Signature = k.sign(&signing_bytes(&other));
    other.signature = sig.to_der().as_bytes().to_vec();
    assert_eq!(
        receive(&other, &s, Some(NOW), &mut seqs, None),
        Action::Store(b"abc".to_vec())
    );
}

// Tests [@ANCHOR: hams_net_bcast_seq_accept]
#[test]
fn seq_extremes_and_equal_not_before() {
    let k = key(1);
    let ch = channel_id("hams.com", "crl-identity");
    let mut t = SeqTable::default();
    assert_eq!(
        t.accept(ch, &signer(&k, 1, 100), 0),
        Ok(()),
        "seq 0 is accepted first"
    );
    assert_eq!(t.accept(ch, &signer(&k, 1, 100), u64::MAX), Ok(()));
    assert_eq!(
        t.accept(ch, &signer(&k, 1, 100), u64::MAX),
        Err(Reject::Replay)
    );
    assert_eq!(
        t.accept(ch, &signer(&k, 2, 100), 1),
        Err(Reject::Replay),
        "a different serial with the same notBefore is not newer"
    );
    assert_eq!(t.accept(ch, &signer(&k, 3, 101), 0), Ok(()));
}

#[test]
fn delta_on_the_wrong_base_or_a_whole_file_over_the_cap_is_a_fetch() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let old: Vec<u8> = (0..3000).map(|i| (i * 7 % 251) as u8).collect();
    let mut new = old.clone();
    new[10] ^= 1;
    let wrong_base: Vec<u8> = old.iter().map(|b| b ^ 1).collect();
    let m = msg(&k, 2, FORMAT_ZSTD, patch(&old, &new), &new);
    let held = Held {
        seq: 1,
        bytes: &wrong_base,
    };
    assert_eq!(
        receive(&m, &s, Some(NOW), &mut SeqTable::default(), Some(&held)),
        Action::Fetch
    );
    // a "whole" payload whose hash does not match the announced one
    let m = msg(&k, 3, FORMAT_WHOLE, b"abc".to_vec(), b"abd");
    assert_eq!(
        receive(&m, &s, Some(NOW), &mut SeqTable::default(), None),
        Action::Fetch
    );
}

// Tests [@ANCHOR: hams_net_bcast_file_matches]
#[test]
fn file_size_limit_is_exactly_max_file() {
    let at = vec![3u8; MAX_FILE];
    assert!(file_matches(&at, &sha256(&at)));
    let over = vec![3u8; MAX_FILE + 1];
    assert!(!file_matches(&over, &sha256(&over)));
    assert!(file_matches(b"", &sha256(b"")));
}

// Tests [@ANCHOR: hams_net_bcast_apply_delta]
#[test]
fn apply_delta_output_limit_is_exactly_max_file_and_truncated_patch_fails() {
    let old: Vec<u8> = (0..2000).map(|i| (i * 7 % 251) as u8).collect();
    let at = vec![0u8; MAX_FILE];
    assert_eq!(
        apply_delta(&old, &patch(&old, &at)).map(|v| v.len()),
        Some(MAX_FILE)
    );
    let p = patch(&old, b"hello world");
    assert_eq!(apply_delta(&old, &p[..p.len() - 1]), None);
    assert_eq!(apply_delta(&old, &[]), None);
}

// Tests [@ANCHOR: hams_net_bcast_encode]
// Tests [@ANCHOR: hams_net_bcast_signing_bytes]
#[test]
fn a_string_longer_than_the_length_field_is_not_encoded_into_a_message_that_decodes_wrongly() {
    let k = key(1);
    let mut m = msg(&k, 1, FORMAT_WHOLE, vec![], b"x");
    m.pub_call = "A".repeat(70_000);
    if let Some(d) = decode(&encode(&m)) {
        assert_eq!(d, m, "a decode that succeeds must equal the original");
    }
}
