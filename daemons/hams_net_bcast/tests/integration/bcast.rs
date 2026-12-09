#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Reliable-broadcast message, envelope, delta and seq rule tests.
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::process::Command;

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

/// A signed message for the `hams.com/crl-identity` channel.
fn msg(k: &SigningKey, seq: u64, format: u8, payload: Vec<u8>, whole: &[u8]) -> Message {
    let mut m = Message {
        channel: channel_id("hams.com", "crl-identity"),
        namespace: "hams.com".into(),
        name: "crl-identity".into(),
        seq,
        issued_at: NOW,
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

fn file(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

fn patch(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut c = zstd::bulk::Compressor::with_dictionary(19, old).unwrap();
    c.long_distance_matching(true).unwrap();
    c.window_log(23).unwrap();
    c.compress(new).unwrap()
}

// Tests [@ANCHOR: hams_net_bcast_channel_id]
// Tests [@ANCHOR: hams_net_bcast_channel_id_type]
#[test]
fn channel_id_is_the_hash_prefix_of_namespace_and_name() {
    let a = channel_id("hams.com", "crl-identity");
    assert_ne!(a, channel_id("hams.com", "crl-relay"));
    assert_ne!(channel_id("a", "bc"), channel_id("ab", "c"));
    assert_eq!(a, channel_id("hams.com", "crl-identity"));
}

// Tests [@ANCHOR: hams_net_bcast_message]
// Tests [@ANCHOR: hams_net_bcast_encode]
// Tests [@ANCHOR: hams_net_bcast_decode]
// Tests [@ANCHOR: hams_net_bcast_cursor]
// Tests [@ANCHOR: hams_net_bcast_cursor_take]
// Tests [@ANCHOR: hams_net_bcast_cursor_arr]
// Tests [@ANCHOR: hams_net_bcast_cursor_u16]
// Tests [@ANCHOR: hams_net_bcast_cursor_string]
// Tests [@ANCHOR: hams_net_bcast_signing_bytes]
#[test]
fn wire_round_trip_and_signing_bytes_cover_every_field() {
    let k = key(1);
    let m = msg(&k, 5, FORMAT_ZSTD, vec![1, 2, 3], b"x");
    let w = encode(&m);
    assert_eq!(decode(&w), Some(m.clone()));
    assert_eq!(decode(&w[..w.len() - 1]), None);
    let mut long = w.clone();
    long.push(0);
    assert_eq!(decode(&long), None);
    let base = signing_bytes(&m);
    let mut c = m.clone();
    c.seq += 1;
    assert_ne!(signing_bytes(&c), base);
    c = m.clone();
    c.payload.push(0);
    assert_ne!(signing_bytes(&c), base);
    c = m.clone();
    c.pub_call = "N0CALL".into();
    assert_ne!(signing_bytes(&c), base);
    c = m.clone();
    c.signature.push(0);
    assert_eq!(signing_bytes(&c), base);
}

// Tests [@ANCHOR: hams_net_bcast_verify_envelope]
// Tests [@ANCHOR: hams_net_bcast_reject]
// Tests [@ANCHOR: hams_net_bcast_signer]
#[test]
fn envelope_checks() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let m = msg(&k, 5, FORMAT_WHOLE, vec![], b"x");
    assert_eq!(verify_envelope(&m, &s, Some(NOW)), Ok(()));
    let mut f = m.clone();
    f.payload = vec![1];
    assert_eq!(
        verify_envelope(&f, &s, Some(NOW)),
        Err(Reject::BadSignature)
    );
    assert_eq!(
        verify_envelope(&m, &signer(&key(2), 1, 100), Some(NOW)),
        Err(Reject::BadSignature)
    );
    let mut wrong = msg(&k, 5, FORMAT_WHOLE, vec![], b"x");
    wrong.name = "other".into();
    let sig: Signature = k.sign(&signing_bytes(&wrong));
    wrong.signature = sig.to_der().as_bytes().to_vec();
    assert_eq!(
        verify_envelope(&wrong, &s, Some(NOW)),
        Err(Reject::ChannelMismatch)
    );
    assert_eq!(
        verify_envelope(&m, &signer(&k, 1, NOW + 1), Some(NOW)),
        Err(Reject::CertNotValid)
    );
    assert_eq!(
        verify_envelope(&m, &s, Some(NOW - MAX_AHEAD - 1)),
        Err(Reject::FromTheFuture)
    );
    assert_eq!(
        verify_envelope(&m, &s, None),
        Ok(()),
        "a CRL message skips the clock check"
    );
}

// Tests [@ANCHOR: hams_net_bcast_seq_accept]
// Tests [@ANCHOR: hams_net_bcast_seq_table]
// Tests [@ANCHOR: hams_net_bcast_seen]
#[test]
fn seq_rule_with_a_rotated_certificate() {
    let k = key(1);
    let ch = channel_id("hams.com", "crl-identity");
    let mut t = SeqTable::default();
    let old = signer(&k, 1, 100);
    assert_eq!(t.accept(ch, &old, 7), Ok(()));
    assert_eq!(t.accept(ch, &old, 7), Err(Reject::Replay));
    assert_eq!(t.accept(ch, &old, 6), Err(Reject::Replay));
    let newer = signer(&k, 2, 200);
    assert_eq!(
        t.accept(ch, &newer, 1),
        Ok(()),
        "rotated certificate restarts seq"
    );
    assert_eq!(
        t.accept(ch, &old, 99),
        Err(Reject::Replay),
        "older certificate refused"
    );
    assert_eq!(t.accept(ch, &newer, 2), Ok(()));
}

// Tests [@ANCHOR: hams_net_bcast_receive]
// Tests [@ANCHOR: hams_net_bcast_held]
// Tests [@ANCHOR: hams_net_bcast_action]
// Tests [@ANCHOR: hams_net_bcast_file_matches]
#[test]
fn forged_envelope_is_dropped_before_any_work() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let old = file(4000);
    let mut new = old.clone();
    new[100] ^= 1;
    let mut m = msg(&k, 2, FORMAT_ZSTD, patch(&old, &new), &new);
    m.payload = b"not even a zstd frame".to_vec();
    let mut seqs = SeqTable::default();
    let held = Held {
        seq: 1,
        bytes: &old,
    };
    assert_eq!(
        receive(&m, &s, Some(NOW), &mut seqs, Some(&held)),
        Action::Drop(Reject::BadSignature)
    );
    // the forged message did not use up seq 2
    let good = msg(&k, 2, FORMAT_ZSTD, patch(&old, &new), &new);
    assert_eq!(
        receive(&good, &s, Some(NOW), &mut seqs, Some(&held)),
        Action::Store(new)
    );
}

#[test]
fn gap_and_unknown_format_and_head_fall_back_to_a_fetch() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let old = file(4000);
    let mut new = old.clone();
    new[5] ^= 1;
    let p = patch(&old, &new);
    let mut seqs = SeqTable::default();
    let held = Held {
        seq: 1,
        bytes: &old,
    };
    let gap = msg(&k, 3, FORMAT_ZSTD, p.clone(), &new);
    assert_eq!(
        receive(&gap, &s, Some(NOW), &mut seqs, Some(&held)),
        Action::Fetch
    );
    let none = msg(&k, 4, FORMAT_ZSTD, p.clone(), &new);
    assert_eq!(
        receive(&none, &s, Some(NOW), &mut seqs, None),
        Action::Fetch
    );
    let unk = msg(&k, 5, 9, p, &new);
    assert_eq!(
        receive(
            &unk,
            &s,
            Some(NOW),
            &mut seqs,
            Some(&Held {
                seq: 4,
                bytes: &old
            })
        ),
        Action::Fetch
    );
    let head = msg(&k, 6, FORMAT_WHOLE, vec![], &new);
    assert_eq!(
        receive(&head, &s, Some(NOW), &mut seqs, None),
        Action::Fetch
    );
    let whole = msg(&k, 7, FORMAT_WHOLE, new.clone(), &new);
    assert_eq!(
        receive(&whole, &s, Some(NOW), &mut seqs, None),
        Action::Store(new)
    );
}

#[test]
fn hash_mismatch_falls_back_to_a_fetch() {
    let k = key(1);
    let s = signer(&k, 1, 100);
    let old = file(4000);
    let mut new = old.clone();
    new[5] ^= 1;
    let mut other = old.clone();
    other[6] ^= 1;
    let mut seqs = SeqTable::default();
    let m = msg(&k, 2, FORMAT_ZSTD, patch(&old, &new), &other);
    assert_eq!(
        receive(
            &m,
            &s,
            Some(NOW),
            &mut seqs,
            Some(&Held {
                seq: 1,
                bytes: &old
            })
        ),
        Action::Fetch
    );
    assert!(file_matches(&other, &sha256(&other)) && !file_matches(&new, &sha256(&other)));
}

// Tests [@ANCHOR: hams_net_bcast_apply_delta]
#[test]
fn apply_delta_caps_output_and_rejects_garbage() {
    let old = file(2000);
    assert_eq!(apply_delta(&old, b"garbage"), None);
    let big = vec![0u8; MAX_FILE + 1];
    assert_eq!(apply_delta(&old, &patch(&old, &big)), None);
    let mut new = old.clone();
    new.extend_from_slice(b"more");
    assert_eq!(apply_delta(&old, &patch(&old, &new)), Some(new));
}

/// A scratch directory that removes itself when dropped, including when a failing test unwinds.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// temp-dir-helper: the returned Scratch removes the directory when dropped
fn scratch_dir() -> Scratch {
    let dir = std::env::temp_dir().join(format!("hams_net_bcast_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

/// The zstd CLI and the Rust crate agree on patch-from, both directions.
#[test]
fn zstd_cli_patch_from_round_trips_with_the_rust_crate() {
    let scratch = scratch_dir();
    let dir = scratch.0.clone();
    let (o, n, p, r) = (
        dir.join("old"),
        dir.join("new"),
        dir.join("patch"),
        dir.join("rebuilt"),
    );
    let old = file(83_000);
    let mut new = old.clone();
    new.splice(40_000..40_000, b"inserted revoked entry".iter().copied());
    std::fs::write(&o, &old).unwrap();
    std::fs::write(&n, &new).unwrap();
    let zstd = |args: &[&str]| {
        let st = Command::new("zstd")
            .args(args)
            .arg("-q")
            .arg("-f")
            .status()
            .expect("zstd CLI");
        assert!(st.success(), "zstd {args:?}");
    };
    let s = |p: &std::path::Path| p.to_str().unwrap().to_string();
    // CLI makes the patch, the crate applies it
    zstd(&[
        "-19",
        &format!("--patch-from={}", s(&o)),
        &s(&n),
        "-o",
        &s(&p),
    ]);
    let cli_patch = std::fs::read(&p).unwrap();
    assert!(cli_patch.len() < 1000, "patch-from is a small delta");
    assert_eq!(apply_delta(&old, &cli_patch), Some(new.clone()));
    // the crate makes the patch, the CLI applies it
    std::fs::write(&p, patch(&old, &new)).unwrap();
    zstd(&[
        "-d",
        &format!("--patch-from={}", s(&o)),
        &s(&p),
        "-o",
        &s(&r),
    ]);
    assert_eq!(std::fs::read(&r).unwrap(), new);
}
