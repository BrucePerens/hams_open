#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The CRL subscriber (`crl_sub`) and the `hams_node_crl` program against a stand-in upstream.
use hams_net_bcast::crl_sub::{CrlSub, Got, Have};
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::net::UdpSocket;
use std::process::Command;
use std::time::Duration;

fn key(n: u8) -> SigningKey {
    SigningKey::from_slice(&[n; 32]).unwrap()
}

fn point(k: &SigningKey) -> [u8; 65] {
    k.verifying_key()
        .to_sec1_point(false)
        .as_bytes()
        .try_into()
        .unwrap()
}

/// A pushed message of `hams.com/<name>` version `seq` whose file is `file`.
fn push(
    k: &SigningKey,
    name: &str,
    seq: u64,
    format: u8,
    payload: Vec<u8>,
    file: &[u8],
) -> Vec<u8> {
    let mut m = Message {
        channel: channel_id("hams.com", name),
        namespace: "hams.com".into(),
        name: name.into(),
        seq,
        issued_at: 4_000_000_000, // far ahead: a CRL message is exempt from the clock check
        pub_call: "hams.com".into(),
        file_sha256: sha256(file),
        delta_format: format,
        cert_fingerprint: issuer_signer(&point(k)).0,
        payload,
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = k.sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    framed(&encode(&m))
}

/// As www.ham sends it: no callsign.
fn framed(body: &[u8]) -> Vec<u8> {
    [&[0u8][..], body].concat()
}

fn delta(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut c = zstd::bulk::Compressor::with_dictionary(19, old).unwrap();
    c.compress(new).unwrap()
}

fn holding(seq: u64, der: &[u8]) -> impl Fn(&str) -> Have + '_ {
    move |_| Have {
        seq,
        der: Some(der.to_vec()),
    }
}

#[test]
fn a_whole_file_or_a_patch_from_the_version_held_is_stored() {
    // Tests [@ANCHOR: hams_net_crl_sub]
    // Tests [@ANCHOR: hams_net_crl_sub_handle]
    let k = key(1);
    let mut sub = CrlSub::new("K6BP", &[point(&k)]).unwrap();
    let old = b"the certificate revocation list, version seven".to_vec();
    let new = b"the certificate revocation list, version eight".to_vec();
    let stored = |seq, der: &[u8]| Got::Store {
        name: "crl-identity",
        seq,
        der: der.to_vec(),
    };
    let whole = push(&k, "crl-identity", 8, FORMAT_WHOLE, new.clone(), &new);
    assert_eq!(sub.handle(&whole, |_| Have::default()), stored(8, &new));
    let patch = push(&k, "crl-identity", 8, FORMAT_ZSTD, delta(&old, &new), &new);
    assert_eq!(sub.handle(&patch, holding(7, &old)), stored(8, &new));
    // a gap, or nothing to patch: download it
    assert_eq!(sub.handle(&patch, holding(6, &old)), Got::Fetch);
    assert_eq!(sub.handle(&patch, |_| Have::default()), Got::Fetch);
    let head = push(&k, "crl-identity", 8, FORMAT_WHOLE, Vec::new(), &new);
    assert_eq!(sub.handle(&head, holding(7, &old)), Got::Fetch);
}

#[test]
fn an_old_forged_or_foreign_message_does_nothing() {
    let k = key(1);
    let mut sub = CrlSub::new("K6BP", &[point(&k)]).unwrap();
    let new = b"list".to_vec();
    let whole = push(&k, "crl-relay", 8, FORMAT_WHOLE, new.clone(), &new);
    assert_eq!(sub.handle(&whole, holding(8, &new)), Got::Nothing);
    assert_eq!(sub.handle(&whole, holding(9, &new)), Got::Nothing);
    let mut forged = whole.clone();
    *forged.last_mut().unwrap() ^= 1;
    assert_eq!(sub.handle(&forged, |_| Have::default()), Got::Nothing);
    let stranger = push(&key(2), "crl-relay", 8, FORMAT_WHOLE, new.clone(), &new);
    assert_eq!(sub.handle(&stranger, |_| Have::default()), Got::Nothing);
    let other = push(&k, "hosts", 8, FORMAT_WHOLE, new.clone(), &new);
    assert_eq!(sub.handle(&other, |_| Have::default()), Got::Nothing);
    assert_eq!(sub.handle(b"junk", |_| Have::default()), Got::Nothing);
}

#[test]
fn a_cookie_is_echoed_once_in_the_next_sub() {
    // Tests [@ANCHOR: hams_net_crl_sub_got]
    // Tests [@ANCHOR: hams_net_crl_sub_have]
    // Tests [@ANCHOR: hams_net_bcast_issuer_signer]
    // Tests [@ANCHOR: hams_node_crl_args_struct]
    // Tests [@ANCHOR: hams_net_crl_sub_sub]
    // Tests [@ANCHOR: hams_net_crl_sub_on_cookie]
    let mut sub = CrlSub::new("k6bp", &[]).unwrap();
    let first = sub.sub("crl-identity", 5);
    assert_eq!(first[..6], *b"\x04K6BP\x01");
    assert_eq!(first.len(), 38);
    assert_eq!(first[30..], [0; 8]);
    let mut cookie = vec![2];
    cookie.extend_from_slice(&channel_id("hams.com", "crl-identity"));
    cookie.extend_from_slice(&[7; 8]);
    assert_eq!(
        sub.handle(&cookie, |_| Have::default()),
        Got::Nothing,
        "unframed"
    );
    let cookie = framed(&cookie);
    let have = |_: &str| Have { seq: 5, der: None };
    let Got::Send(again) = sub.handle(&cookie, have) else {
        panic_free_fail();
    };
    assert_eq!(again[30..], [7; 8]);
    assert_eq!(again[..30], first[..30]);
    assert_eq!(sub.handle(&cookie, have), Got::Nothing);
}

fn panic_free_fail() -> ! {
    unreachable!("the cookie was not answered with a SUB")
}

#[test]
fn the_program_subscribes_and_writes_the_files_hams_ssh_certs_reads() {
    // Tests [@ANCHOR: hams_node_crl_main]
    // Tests [@ANCHOR: hams_node_crl_run]
    // Tests [@ANCHOR: hams_node_crl_args]
    // Tests [@ANCHOR: hams_node_crl_socket]
    // Tests [@ANCHOR: hams_node_crl_have]
    // Tests [@ANCHOR: hams_node_crl_keep]
    // Tests [@ANCHOR: hams_node_crl_write]
    // Tests [@ANCHOR: hams_node_crl_path]
    let scratch = crate::hub_issue::scratch("node_crl");
    let dir = scratch.0.clone();
    let k = key(3);
    let hex: String = point(&k).iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(dir.join("keys"), hex).unwrap();
    let upstream = UdpSocket::bind("127.0.0.1:0").unwrap();
    upstream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let crl = dir.join("crl.pem");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hams_node_crl"))
        .arg("--call")
        .arg("K6BP")
        .arg("--crl")
        .arg(&crl)
        .arg("--keys")
        .arg(dir.join("keys"))
        .arg("--upstream")
        .arg(upstream.local_addr().unwrap().to_string())
        .arg("--fetch")
        .arg(format!("touch {}", dir.join("fetched").display()))
        .spawn()
        .unwrap();
    let mut buf = [0u8; 100];
    let file = vec![0x30; 100];
    let mut peer = None;
    for _ in 0..2 {
        let (n, from) = upstream.recv_from(&mut buf).unwrap();
        assert_eq!((n, &buf[..6]), (38, &b"\x04K6BP\x01"[..]));
        peer = Some(from);
    }
    let peer = peer.unwrap();
    upstream
        .send_to(
            &push(&k, "crl-identity", 9, FORMAT_WHOLE, file.clone(), &file),
            peer,
        )
        .unwrap();
    // a head alone for the other channel: the download command runs
    upstream
        .send_to(
            &push(&k, "crl-relay", 4, FORMAT_WHOLE, Vec::new(), &file),
            peer,
        )
        .unwrap();
    let mut waited = 0;
    while !dir.join("fetched").exists() && waited < 200 {
        std::thread::sleep(Duration::from_millis(100));
        waited += 1;
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(dir.join("fetched").exists());
    let pem = std::fs::read_to_string(dir.join("crl.pem.identity")).unwrap();
    assert!(pem.starts_with("-----BEGIN X509 CRL-----\n"));
    assert_eq!(std::fs::read_to_string(&crl).unwrap(), pem);
    assert_eq!(
        std::fs::read_to_string(dir.join("crl.pem.identity.seq")).unwrap(),
        "9\n"
    );
}

#[test]
fn a_subscriber_needs_a_callsign_and_drops_a_bad_callsign_field() {
    // Tests [@ANCHOR: hams_net_crl_sub_unframe]
    // Tests [@ANCHOR: hams_net_crl_sub_new]
    for bad in ["", "K6 BP", "ABCDEFGHIJKLMNOPQ"] {
        assert!(CrlSub::new(bad, &[]).is_none(), "{bad}");
    }
    let mut sub = CrlSub::new("K6BP", &[]).unwrap();
    for bad in [
        &b""[..],
        b"\x04K6B",
        b"\x02\x00\x01",
        b"\x11AAAAAAAAAAAAAAAAA",
    ] {
        assert_eq!(sub.handle(bad, |_| Have::default()), Got::Nothing);
    }
}
