//! The node's delegation files: reload, withdrawal, clashing issuers and which channels the delegation's key signs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hams_net_bcast::delegation_files::Delegations;
use hams_net_bcast::flood::issuer_list_channel;
use hams_net_bcast::{channel_id, issuer_signer, Message};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::path::PathBuf;

fn point(k: &SigningKey) -> [u8; 65] {
    let mut p = [0u8; 65];
    p.copy_from_slice(k.verifying_key().to_sec1_point(false).as_bytes());
    p
}

/// An anchor-approved record of `prefix` for `issuer`, the issuer's key being `issuer_key`.
fn record(anchor: &SigningKey, prefix: &str, issuer: &str, issuer_key: &SigningKey) -> String {
    let hex: String = point(issuer_key)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let text = format!("hamlink-delegation 1\nprefix {prefix}\nissuer {issuer}\nkey {hex}\n");
    let sig: Signature = anchor.sign(text.as_bytes());
    format!(
        "{text}anchor {}\n",
        STANDARD.encode(sig.to_der().as_bytes())
    )
}

fn message(namespace: &str, name: &str, key: &SigningKey) -> Message {
    Message {
        channel: channel_id(namespace, name),
        namespace: namespace.to_string(),
        name: name.to_string(),
        cert_fingerprint: issuer_signer(&point(key)).0,
        seq: 1,
        issued_at: 0,
        pub_call: namespace.to_string(),
        file_sha256: [0; 32],
        delta_format: 0,
        payload: Vec::new(),
        signature: Vec::new(),
        chain: Vec::new(),
    }
}

#[test]
// Tests [@ANCHOR: hams_net_delegation_files]
// Tests [@ANCHOR: hams_net_delegation_files_read]
// Tests [@ANCHOR: hams_net_delegation_files_reload]
// Tests [@ANCHOR: hams_net_delegation_files_list]
// Tests [@ANCHOR: hams_net_delegation_files_signer]
fn files_are_loaded_kept_withdrawn_and_their_keys_scoped() {
    let dir = std::env::temp_dir().join(format!("hams-delegfiles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths: Vec<PathBuf> = vec![dir.join("a"), dir.join("b")];
    let anchor = SigningKey::from_slice(&[9; 32]).unwrap();
    let pinned = [point(&anchor)];
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let other = SigningKey::from_slice(&[8; 32]).unwrap();
    let mut d = Delegations::default();

    std::fs::write(&paths[0], record(&anchor, "44.0.0.0/24", "K1ABC", &key)).unwrap();
    assert!(d.reload(&paths, &[], &pinned, 0).is_empty());
    assert_eq!(d.list().len(), 1);
    assert_eq!(d.list()[0].issuer, "K1ABC");

    let m = message("K1ABC", "hamlink-hubs", &key);
    assert_eq!(m.channel, issuer_list_channel("K1ABC"));
    assert_eq!(d.signer(&m).unwrap().unwrap().callsign, "K1ABC");
    assert!(d
        .signer(&message("K1ABC", "hamlink-grants", &key))
        .unwrap()
        .is_some());
    assert!(d
        .signer(&message("K1ABC", "hamlink-hubs", &other))
        .unwrap()
        .is_none());
    // the key signs nothing else: not the issuer's routing file, not another namespace
    assert!(d
        .signer(&message("K1ABC", "hamlink-routes", &key))
        .is_none());
    assert!(d
        .signer(&message("hams.com", "hamlink-hubs", &key))
        .is_none());

    std::fs::write(&paths[0], "garbage\n").unwrap();
    assert_eq!(d.reload(&paths, &[], &pinned, 0).len(), 1);
    assert_eq!(d.list().len(), 1, "the last good record stays");

    std::fs::write(&paths[1], record(&anchor, "44.0.1.0/24", "K1ABC", &other)).unwrap();
    assert!(!d.reload(&paths, &[], &pinned, 0).is_empty());
    assert!(d.list().is_empty(), "two keys under one issuer name");

    std::fs::remove_file(&paths[0]).unwrap();
    d.reload(&paths, &[], &pinned, 0);
    assert_eq!(d.list().len(), 1);
    std::fs::remove_file(&paths[1]).unwrap();
    d.reload(&paths, &[], &pinned, 0);
    assert!(d.list().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}
