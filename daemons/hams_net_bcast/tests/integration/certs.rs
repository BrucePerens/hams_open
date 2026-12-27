#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The certificate store: chain to a pinned root, CRL, callsign of the channel, pinned relay issuer keys. Certificates are made with
//! the openssl tool in a scratch directory.
use hams_net_bcast::certs::*;
use hams_net_bcast::flood::route_channel;
use hams_net_bcast::*;
use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::x509::X509;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::SigningKey;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Scratch directory removed when dropped.
pub(crate) struct Scratch(pub(crate) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// temp-dir-helper: the returned Scratch removes the directory when dropped
pub(crate) fn scratch(n: &str) -> Scratch {
    let d = std::env::temp_dir().join(format!("hams_net_bcast_certs_{n}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

fn run(dir: &Path, args: &[&str]) {
    let o = Command::new("openssl")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// A root in `d` named `root` (`root.pem`, `root.key`) with its CA database.
pub(crate) fn make_root(d: &Path, root: &str) {
    run(
        d,
        &[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-days",
            "3650",
            "-subj",
            &format!("/CN={root}"),
            "-keyout",
            &format!("{root}.key"),
            "-out",
            &format!("{root}.pem"),
        ],
    );
    std::fs::write(d.join(format!("{root}.index")), "").unwrap();
    std::fs::write(d.join(format!("{root}.serial")), "10\n").unwrap();
    std::fs::write(d.join(format!("{root}.crlnumber")), "01\n").unwrap();
    std::fs::write(
        d.join(format!("{root}.cnf")),
        format!("[ca]\ndefault_ca=c\n[c]\ndatabase={root}.index\nserial={root}.serial\ncrlnumber={root}.crlnumber\nnew_certs_dir=.\ndefault_md=sha256\ndefault_crl_days=30\npolicy=p\n[p]\ncommonName=supplied\ncallsign=optional\n"),
    )
    .unwrap();
}

/// A P-256 leaf `name` with callsign `call`, signed by `root`.
pub(crate) fn make_leaf(d: &Path, root: &str, name: &str, call: &str) {
    std::fs::write(
        d.join(format!("{name}.req")),
        format!("oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\ncallsign={call}\nCN={name}\n"),
    )
    .unwrap();
    run(
        d,
        &[
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-config",
            &format!("{name}.req"),
            "-keyout",
            &format!("{name}.key"),
            "-out",
            &format!("{name}.csr"),
        ],
    );
    // the root's config names the callsign attribute as well
    let cnf = std::fs::read_to_string(d.join(format!("{root}.cnf"))).unwrap();
    if !cnf.contains("oid_section") {
        std::fs::write(
            d.join(format!("{root}.cnf")),
            format!("oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n{cnf}"),
        )
        .unwrap();
    }
    run(
        d,
        &[
            "ca",
            "-batch",
            "-config",
            &format!("{root}.cnf"),
            "-cert",
            &format!("{root}.pem"),
            "-keyfile",
            &format!("{root}.key"),
            "-in",
            &format!("{name}.csr"),
            "-out",
            &format!("{name}.pem"),
            "-notext",
            "-days",
            "30",
        ],
    );
}

fn read(d: &Path, f: &str) -> Vec<u8> {
    std::fs::read(d.join(f)).unwrap()
}

/// The DER of the certificate `name.pem`: what a message presents in its chain.
fn der(d: &Path, name: &str) -> Vec<u8> {
    X509::from_pem(&read(d, &format!("{name}.pem")))
        .unwrap()
        .to_der()
        .unwrap()
}

fn fp(d: &Path, name: &str) -> [u8; 32] {
    let c = X509::from_pem(&read(d, &format!("{name}.pem"))).unwrap();
    c.digest(MessageDigest::sha256())
        .unwrap()
        .to_vec()
        .try_into()
        .unwrap()
}

/// A message on `ns/hamlink-route` signed with the leaf `name`.
fn signed(d: &Path, name: &str, ns: &str) -> Message {
    let mut m = Message {
        channel: route_channel(ns),
        namespace: ns.into(),
        name: "hamlink-route".into(),
        seq: 1,
        issued_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        pub_call: ns.into(),
        file_sha256: sha256(b"x"),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: fp(d, name),
        payload: b"x".to_vec(),
        signature: vec![],
        chain: vec![der(d, name)],
    };
    let key = PKey::private_key_from_pem(&read(d, &format!("{name}.key"))).unwrap();
    let mut s = openssl::sign::Signer::new(MessageDigest::sha256(), &key).unwrap();
    s.update(&signing_bytes(&m)).unwrap();
    m.signature = s.sign_to_vec().unwrap();
    m
}

fn issuer_key() -> SigningKey {
    SigningKey::from_slice(&[3; 32]).unwrap()
}

fn pub65(k: &SigningKey) -> [u8; 65] {
    k.verifying_key()
        .to_sec1_point(false)
        .as_bytes()
        .try_into()
        .unwrap()
}

// Tests [@ANCHOR: hams_net_certs_store]
// Tests [@ANCHOR: hams_net_certs_new]
// Tests [@ANCHOR: hams_net_certs_trusted]
// Tests [@ANCHOR: hams_net_certs_signer]
// Tests [@ANCHOR: hams_net_certs_callsign]
// Tests [@ANCHOR: hams_net_certs_sec1]
// Tests [@ANCHOR: hams_net_certs_unix]
// Tests [@ANCHOR: hams_net_certs_member_key]
#[test]
fn a_certificate_signs_for_its_callsign_only_when_it_chains_to_the_root_and_is_not_revoked() {
    let s = scratch("main");
    let d = &s.0;
    make_root(d, "root");
    make_root(d, "other");
    make_leaf(d, "root", "hub", "K6BP");
    make_leaf(d, "root", "gone", "K6BP");
    make_leaf(d, "other", "stranger", "K6BP");
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-revoke",
            "gone.pem",
        ],
    );
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-gencrl",
            "-out", "crl.pem",
        ],
    );
    // a CRL that the root did not sign is ignored
    run(
        d,
        &[
            "ca",
            "-config",
            "other.cnf",
            "-cert",
            "other.pem",
            "-keyfile",
            "other.key",
            "-revoke",
            "stranger.pem",
        ],
    );
    run(
        d,
        &[
            "ca",
            "-config",
            "other.cnf",
            "-cert",
            "other.pem",
            "-keyfile",
            "other.key",
            "-gencrl",
            "-out",
            "othercrl.pem",
        ],
    );
    let mut crls = read(d, "crl.pem");
    crls.extend(read(d, "othercrl.pem"));
    // no certificate is on hand: every signer certificate arrives in its message
    let store = CertStore::new(&read(d, "root.pem"), &crls, &[], &[pub65(&issuer_key())]).unwrap();

    let m = signed(d, "hub", "K6BP");
    let signer = store.signer(&m).expect("a trusted certificate of K6BP");
    assert_eq!(
        verify_envelope(&m, &signer, None),
        Ok(()),
        "the signature checks against the key the store returned"
    );
    assert!(signer.not_before > 1_700_000_000 && signer.not_after > signer.not_before);
    assert!(
        store.signer(&signed(d, "hub", "W1AW")).is_none(),
        "another callsign's channel"
    );
    assert!(
        store.signer(&signed(d, "gone", "K6BP")).is_none(),
        "revoked"
    );
    assert!(
        store.signer(&signed(d, "stranger", "K6BP")).is_none(),
        "another root: the other root's CRL does not count either, and the chain fails"
    );

    // a member certificate by hex fingerprint
    let hex: String = fp(d, "hub").iter().map(|b| format!("{b:02x}")).collect();
    let (_, nb, call) = store
        .member_key(&hex, &[])
        .expect("trusted member certificate");
    assert_eq!(nb, signer.not_before);
    assert_eq!(call, signer.callsign, "the callsign of the certificate");
    assert!(store.member_key(&"00".repeat(32), &[]).is_none());
    assert!(store.member_key("zz", &[]).is_none());
    let gone: String = fp(d, "gone").iter().map(|b| format!("{b:02x}")).collect();
    assert!(store.member_key(&gone, &[]).is_none());

    // hams.com channels: the pinned issuer key, by the fingerprint of its SubjectPublicKeyInfo
    let mut spki = vec![
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    spki.extend(pub65(&issuer_key()));
    let mut h = Message {
        channel: channel_id("hams.com", "hamlink-hubs"),
        namespace: "hams.com".into(),
        name: "hamlink-hubs".into(),
        seq: 1,
        issued_at: 1,
        pub_call: "hams.com".into(),
        file_sha256: sha256(b"x"),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: sha256(&spki),
        payload: b"x".to_vec(),
        signature: vec![],
        chain: vec![],
    };
    let sig: p256::ecdsa::Signature = issuer_key().sign(&signing_bytes(&h));
    h.signature = sig.to_der().as_bytes().to_vec();
    let is = store.signer(&h).expect("pinned issuer");
    assert_eq!(verify_envelope(&h, &is, None), Ok(()));
    h.cert_fingerprint = [1; 32];
    assert!(store.signer(&h).is_none(), "an unpinned key");
}

// Tests [@ANCHOR: hams_net_certs_signer]
#[test]
fn a_router_holding_no_crl_accepts_a_hubs_message() {
    let s = scratch("nocrl");
    let d = &s.0;
    make_root(d, "root");
    make_leaf(d, "root", "hub", "K6BP");
    let store = CertStore::new(&read(d, "root.pem"), &[], &[], &[pub65(&issuer_key())]).unwrap();
    let m = signed(d, "hub", "K6BP");
    let signer = store.signer(&m).expect("no CRL held: not revoked");
    assert_eq!(verify_envelope(&m, &signer, None), Ok(()));
}

// Tests [@ANCHOR: hams_net_certs_signer]
// Tests [@ANCHOR: hams_net_certs_inherit]
#[test]
fn a_never_before_seen_hub_certificate_in_the_message_chain_is_accepted_or_refused_on_its_own() {
    let s = scratch("inband");
    let d = &s.0;
    make_root(d, "root");
    make_root(d, "other");
    make_leaf(d, "root", "hub", "K6BP");
    make_leaf(d, "root", "gone", "K6BP");
    make_leaf(d, "other", "stranger", "K6BP");
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-revoke",
            "gone.pem",
        ],
    );
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-gencrl",
            "-out", "crl.pem",
        ],
    );
    let store = CertStore::new(
        &read(d, "root.pem"),
        &read(d, "crl.pem"),
        &[],
        &[pub65(&issuer_key())],
    )
    .unwrap();
    let m = signed(d, "hub", "K6BP");
    let sg = store.signer(&m).expect("valid certificate presented");
    assert_eq!(verify_envelope(&m, &sg, None), Ok(()));
    // unknown issuer: a chain naming the stranger's own root is not trusted (roots are the node's anchors only)
    let mut x = signed(d, "stranger", "K6BP");
    x.chain.push(der(d, "other"));
    assert!(store.signer(&x).is_none(), "unknown issuer");
    assert!(
        store.signer(&signed(d, "gone", "K6BP")).is_none(),
        "revoked"
    );
    assert!(
        store.signer(&signed(d, "hub", "W1AW")).is_none(),
        "wrong callsign"
    );
    let mut y = signed(d, "hub", "K6BP");
    y.chain = vec![der(d, "stranger")];
    assert!(
        store.signer(&y).is_none(),
        "first cert does not hash to the fingerprint"
    );
    let mut z = signed(d, "hub", "K6BP");
    z.chain.clear();
    assert!(store.signer(&z).is_none(), "no chain presented");
    // the presented certificate answers an attach line, and survives a reload of the files
    let hex: String = fp(d, "hub").iter().map(|b| format!("{b:02x}")).collect();
    assert!(store.member_key(&hex, &[]).is_some());
    let fresh = CertStore::new(&read(d, "root.pem"), &[], &[], &[pub65(&issuer_key())]).unwrap();
    assert!(fresh.member_key(&hex, &[]).is_none());
    fresh.inherit(&store);
    assert!(fresh.member_key(&hex, &[]).is_some());
}

// Tests [@ANCHOR: hams_net_certs_new]
// Tests [@ANCHOR: hams_net_certs_trusted]
// Tests [@ANCHOR: hams_net_certs_signer]
#[test]
fn a_crl_signed_by_an_intermediate_on_hand_revokes_and_a_signer_chain_through_it_is_trusted() {
    let s = scratch("intermediate");
    let d = &s.0;
    make_root(d, "root");
    make_root(d, "ops");
    // `ops` becomes an operating CA below the root (make_root made it self-signed)
    run(
        d,
        &[
            "req", "-new", "-key", "ops.key", "-subj", "/CN=ops", "-out", "ops.csr",
        ],
    );
    std::fs::write(d.join("ext.cnf"), "basicConstraints=critical,CA:TRUE\n").unwrap();
    run(
        d,
        &[
            "x509",
            "-req",
            "-in",
            "ops.csr",
            "-CA",
            "root.pem",
            "-CAkey",
            "root.key",
            "-CAcreateserial",
            "-days",
            "30",
            "-extfile",
            "ext.cnf",
            "-out",
            "ops.pem",
        ],
    );
    make_leaf(d, "ops", "hub", "K6BP");
    make_leaf(d, "ops", "gone", "K6BP");
    run(
        d,
        &[
            "ca", "-config", "ops.cnf", "-cert", "ops.pem", "-keyfile", "ops.key", "-revoke",
            "gone.pem",
        ],
    );
    run(
        d,
        &[
            "ca", "-config", "ops.cnf", "-cert", "ops.pem", "-keyfile", "ops.key", "-gencrl",
            "-out", "crl.pem",
        ],
    );
    let (root, crl, ops) = (read(d, "root.pem"), read(d, "crl.pem"), read(d, "ops.pem"));
    let issuer = [pub65(&issuer_key())];
    // the intermediate on hand: its CRL counts, and a signer certificate under it is trusted
    let store = CertStore::new(&root, &crl, &ops, &issuer).unwrap();
    let mut hub = signed(d, "hub", "K6BP");
    let sg = store
        .signer(&hub)
        .expect("a signer under an intermediate on hand");
    assert_eq!(verify_envelope(&hub, &sg, None), Ok(()));
    let mut gone = signed(d, "gone", "K6BP");
    gone.chain.push(der(d, "ops"));
    assert!(
        store.signer(&gone).is_none(),
        "revoked by the intermediate's CRL"
    );
    // the intermediate not on hand: its CRL is not one a root signed, so it is ignored (nothing held counts as not revoked)
    let bare = CertStore::new(&root, &crl, &[], &issuer).unwrap();
    assert!(
        bare.signer(&hub).is_none(),
        "the intermediate is neither on hand nor presented"
    );
    hub.chain.push(der(d, "ops"));
    assert!(
        bare.signer(&hub).is_some(),
        "presented intermediate, trusted"
    );
    assert!(
        bare.signer(&gone).is_some(),
        "an intermediate's CRL is ignored unless the intermediate is on hand"
    );
}

// Tests [@ANCHOR: hams_net_certs_signer]
#[test]
fn a_node_holding_only_the_packaged_anchors_accepts_a_signed_routing_message() {
    let s = scratch("onlyanchors");
    let d = &s.0;
    make_root(d, "root");
    make_leaf(d, "root", "hub", "K6BP");
    // no CRL file, no intermediates file: both empty, as on a node that has never fetched anything
    let store = CertStore::new(&read(d, "root.pem"), &[], b"\n", &[pub65(&issuer_key())]).unwrap();
    let m = signed(d, "hub", "K6BP");
    let signer = store
        .signer(&m)
        .expect("only anchors present: still accepted");
    assert_eq!(verify_envelope(&m, &signer, None), Ok(()));
}

// Tests [@ANCHOR: hams_net_certs_new]
// Tests [@ANCHOR: hams_net_certs_trusted]
#[test]
fn a_crl_revokes_only_certificates_of_its_own_issuer_even_with_the_same_serial() {
    let s = scratch("sameserial");
    let d = &s.0;
    make_root(d, "root");
    make_root(d, "other");
    // both CAs hand out serial 0x11 to their second certificate
    make_leaf(d, "root", "r1", "K6BP");
    make_leaf(d, "root", "gone", "K6BP");
    make_leaf(d, "other", "o1", "K6BP");
    make_leaf(d, "other", "fine", "K6BP");
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-revoke",
            "gone.pem",
        ],
    );
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-gencrl",
            "-out", "crl.pem",
        ],
    );
    let mut roots = read(d, "root.pem");
    roots.extend(read(d, "other.pem"));
    // both roots are pinned; only root's CRL is held, other has none (not revoked)
    let store = CertStore::new(&roots, &read(d, "crl.pem"), &[], &[pub65(&issuer_key())]).unwrap();
    assert!(
        store.signer(&signed(d, "gone", "K6BP")).is_none(),
        "revoked by its own issuer's CRL"
    );
    assert!(
        store.signer(&signed(d, "fine", "K6BP")).is_some(),
        "same serial, other issuer: the root's CRL does not revoke it"
    );
}

// Tests [@ANCHOR: hams_net_certs_callsign]
#[test]
fn the_callsign_is_found_after_something_in_the_process_registered_its_oid_by_name() {
    // hub_issue (and an OpenSSL config oid_section) register the OID; to_string then gives "callsign", not the dotted form
    let _ = openssl::nid::Nid::create(CALLSIGN_OID, "callsign", "callsign");
    let s = scratch("registered");
    let d = &s.0;
    make_root(d, "root");
    make_leaf(d, "root", "hub", "K6BP");
    let store = CertStore::new(&read(d, "root.pem"), &[], &[], &[]).unwrap();
    assert!(store.signer(&signed(d, "hub", "K6BP")).is_some());
}

// Tests [@ANCHOR: hams_net_certs_callsign]
// Tests [@ANCHOR: hams_net_certs_member_key]
#[test]
fn a_certificate_with_no_callsign_or_two_callsigns_signs_for_nobody_and_is_no_member() {
    let s = scratch("callsigns");
    let d = &s.0;
    make_root(d, "root");
    make_leaf(d, "root", "one", "K6BP");
    // no callsign attribute: a plain CN-only certificate
    std::fs::write(
        d.join("none.req"),
        "[req]\ndistinguished_name=dn\nprompt=no\n[dn]\nCN=none\n",
    )
    .unwrap();
    run(
        d,
        &[
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-config",
            "none.req",
            "-keyout",
            "none.key",
            "-out",
            "none.csr",
        ],
    );
    run(
        d,
        &[
            "ca", "-batch", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key",
            "-in", "none.csr", "-out", "none.pem", "-notext", "-days", "30",
        ],
    );
    // two callsign attributes
    std::fs::write(
        d.join("two.req"),
        "oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\n0.callsign=K6BP\n1.callsign=W1AW\nCN=two\n",
    )
    .unwrap();
    run(
        d,
        &[
            "req",
            "-new",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-config",
            "two.req",
            "-keyout",
            "two.key",
            "-out",
            "two.csr",
        ],
    );
    run(
        d,
        &[
            "ca",
            "-batch",
            "-config",
            "root.cnf",
            "-cert",
            "root.pem",
            "-keyfile",
            "root.key",
            "-in",
            "two.csr",
            "-out",
            "two.pem",
            "-notext",
            "-days",
            "30",
            "-preserveDN",
        ],
    );
    let store = CertStore::new(&read(d, "root.pem"), &[], &[], &[]).unwrap();
    assert!(store.signer(&signed(d, "one", "K6BP")).is_some(), "control");
    for (name, ns) in [("none", "K6BP"), ("two", "K6BP"), ("two", "W1AW")] {
        assert!(
            store.signer(&signed(d, name, ns)).is_none(),
            "{name} for {ns}"
        );
        // presented once, it is still no member: the fingerprint opens nothing
        let hex: String = fp(d, name).iter().map(|b| format!("{b:02x}")).collect();
        assert!(store.member_key(&hex, &[]).is_none(), "{name}");
    }
    // a 64-character string that is not hex, and one of the wrong length
    assert!(store.member_key(&"zz".repeat(32), &[]).is_none());
    assert!(store.member_key(&"ab".repeat(31), &[]).is_none());
}

// Tests [@ANCHOR: hams_net_certs_member_key]
#[test]
fn a_member_certificate_presented_with_the_attach_line_resolves_with_no_earlier_message() {
    let s = scratch("attach");
    let d = &s.0;
    make_root(d, "root");
    make_root(d, "other");
    make_leaf(d, "root", "member", "KJ6OWN");
    make_leaf(d, "root", "gone", "KJ6OWN");
    make_leaf(d, "other", "stranger", "KJ6OWN");
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-revoke",
            "gone.pem",
        ],
    );
    run(
        d,
        &[
            "ca", "-config", "root.cnf", "-cert", "root.pem", "-keyfile", "root.key", "-gencrl",
            "-out", "crl.pem",
        ],
    );
    // a node that has seen no message at all
    let store = CertStore::new(&read(d, "root.pem"), &read(d, "crl.pem"), &[], &[]).unwrap();
    let hexfp = |n: &str| -> String { fp(d, n).iter().map(|b| format!("{b:02x}")).collect() };
    let (_, _, call) = store
        .member_key(&hexfp("member"), &[der(d, "member")])
        .expect("the chain presented with the statement resolves it");
    assert_eq!(call, "KJ6OWN");
    assert!(
        store.member_key(&hexfp("member"), &[]).is_none(),
        "nothing presented, nothing seen"
    );
    assert!(
        store
            .member_key(&hexfp("member"), &[der(d, "gone")])
            .is_none(),
        "a certificate that does not hash to the fingerprint is not the member's"
    );
    assert!(
        store
            .member_key(&hexfp("gone"), &[der(d, "gone")])
            .is_none(),
        "revoked"
    );
    assert!(
        store
            .member_key(&hexfp("stranger"), &[der(d, "stranger")])
            .is_none(),
        "chains to another root"
    );
}
