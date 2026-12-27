//! Delegation records: a real APNIC checklist and chain against the shipped trust anchor locators, and generated RPKI chains
//! for the valid, out-of-resources and tampered cases.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hams_net_bcast::delegation::Proof;
use hams_net_bcast::delegation_proof::{
    checklist_depth, read_checklist, verify, Refusal, RIR_TALS,
};
use hams_net_bcast::routing::Prefix;
use openssl::x509::X509;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::path::{Path, PathBuf};
use std::process::Command;

/// 2026-06-01, inside the validity of the recorded APNIC objects.
const THEN: u64 = 1_780_272_000;

fn data(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/rpki")
            .join(name),
    )
    .unwrap()
}

#[test]
// Verifies [@ANCHOR: hams_net_delegation_proof_read_checklist]
// Verifies [@ANCHOR: hams_net_delegation_proof_certificate]
// Verifies [@ANCHOR: hams_net_delegation_proof_content]
// Verifies [@ANCHOR: hams_net_delegation_proof_checklist]
// Verifies [@ANCHOR: hams_net_delegation_proof_blocks]
// Verifies [@ANCHOR: hams_net_delegation_proof_address]
// Verifies [@ANCHOR: hams_net_delegation_proof_spki]
// Verifies [@ANCHOR: hams_net_delegation_proof_signed_by]
// Verifies [@ANCHOR: hams_net_delegation_proof_is_ca]
// Verifies [@ANCHOR: hams_net_delegation_proof_verify_checklist]
fn a_real_apnic_checklist_chains_to_the_shipped_locator() {
    let list = read_checklist(&data("apnictraining-test.sig")).unwrap();
    let cas: Vec<X509> = (1..=4)
        .map(|i| X509::from_der(&data(&format!("c{i}.cer"))).unwrap())
        .collect();
    let p = &Prefix::parse("2406:6400:1::/48").unwrap();
    assert_eq!(checklist_depth(&list, &cas, &RIR_TALS, p, THEN), Ok(3));
    // held by the issuing CA but not attested by the checklist
    let other = Prefix::parse("2001:df2:ee00::/48").unwrap();
    assert_eq!(
        checklist_depth(&list, &cas, &RIR_TALS, &other, THEN),
        Err(Refusal::OutOfResources)
    );
    let missing = checklist_depth(&list, &cas[..3], &RIR_TALS, p, THEN);
    assert_eq!(missing, Err(Refusal::BadChain));
    let expired = checklist_depth(&list, &cas, &RIR_TALS, p, 2_000_000_000);
    assert_eq!(expired, Err(Refusal::BadChain));
}

fn run(dir: &Path, args: &[&str]) {
    let out = Command::new("openssl")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A certificate `name` signed by `parent` (itself when none) holding `ip` (the value of sbgp-ipAddrBlock).
fn cert(dir: &Path, name: &str, parent: Option<&str>, ca: bool, ip: &str) {
    let ext = format!(
        "[e]\nbasicConstraints=critical,CA:{}\nsubjectKeyIdentifier=hash\nsbgp-ipAddrBlock=critical,{ip}\n",
        if ca { "TRUE" } else { "FALSE" }
    );
    std::fs::write(dir.join(format!("{name}.ext")), ext).unwrap();
    let subject = format!("/CN={name}");
    let (key, csr, pem, ext) = (
        format!("{name}.key"),
        format!("{name}.csr"),
        format!("{name}.pem"),
        format!("{name}.ext"),
    );
    run(
        dir,
        &[
            "req", "-newkey", "rsa:2048", "-nodes", "-keyout", &key, "-out", &csr, "-subj",
            &subject,
        ],
    );
    let mut args = vec![
        "x509",
        "-req",
        "-in",
        &csr,
        "-out",
        &pem,
        "-days",
        "30",
        "-extfile",
        &ext,
        "-extensions",
        "e",
    ];
    let (pc, pk);
    match parent {
        Some(p) => {
            pc = format!("{p}.pem");
            pk = format!("{p}.key");
            args.extend(["-CA", &pc, "-CAkey", &pk]);
        }
        None => args.extend(["-signkey", &key]),
    }
    run(dir, &args);
}

fn der(dir: &Path, name: &str) -> Vec<u8> {
    X509::from_pem(&std::fs::read(dir.join(format!("{name}.pem"))).unwrap())
        .unwrap()
        .to_der()
        .unwrap()
}

fn tlv(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut v = vec![tag];
    match body.len() {
        n if n < 128 => v.push(n as u8),
        n if n < 256 => v.extend([0x81, n as u8]),
        n => v.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    v.extend(body);
    v
}

/// RFC 9323 eContent attesting `2001:db8::/32` and listing `file`.
fn econtent(file: &[u8]) -> Vec<u8> {
    let family = tlv(
        0x30,
        &[
            &tlv(0x04, &[&[0, 2]]),
            &tlv(0x30, &[&tlv(0x03, &[&[0, 0x20, 0x01, 0x0d, 0xb8]])]),
        ],
    );
    let resources = tlv(0x30, &[&tlv(0xA1, &[&tlv(0x30, &[&family])])]);
    let sha256 = tlv(
        0x30,
        &[&tlv(0x06, &[&[0x60, 0x86, 0x48, 0x01, 0x65, 3, 4, 2, 1]])],
    );
    let hash = hams_net_bcast::sha256(file);
    let list = tlv(0x30, &[&tlv(0x30, &[&tlv(0x04, &[&hash])])]);
    tlv(0x30, &[&resources, &sha256, &list])
}

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn head(prefix: &str, issuer: &str) -> String {
    let point = key().verifying_key().to_sec1_point(false);
    let hex: String = point
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("hamlink-delegation 1\nprefix {prefix}\nissuer {issuer}\nkey {hex}\n")
}

/// A generated RPKI: ta -> ca -> ee, each inside the one above, and the trust anchor's locator.
struct Rpki {
    dir: PathBuf,
    tal: String,
}

impl Rpki {
    fn new(tag: &str, ee_ip: &str) -> Rpki {
        let dir = std::env::temp_dir().join(format!("hams-deleg-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        cert(&dir, "ta", None, true, "IPv6:::/0");
        cert(&dir, "ca", Some("ta"), true, "IPv6:2001:db8::/32");
        cert(&dir, "ee", Some("ca"), false, ee_ip);
        let ta = X509::from_der(&der(&dir, "ta")).unwrap();
        let spki = ta.public_key().unwrap().public_key_to_der().unwrap();
        let tal = format!(
            "# test\nhttps://example.invalid/ta.cer\n\n{}\n",
            STANDARD.encode(spki)
        );
        Rpki { dir, tal }
    }

    fn record(&self, head: &str, listed: &str) -> Vec<u8> {
        std::fs::write(self.dir.join("content"), econtent(listed.as_bytes())).unwrap();
        run(
            &self.dir,
            &[
                "cms",
                "-sign",
                "-binary",
                "-nodetach",
                "-nosmimecap",
                "-keyid",
                "-md",
                "sha256",
                "-econtent_type",
                "1.2.840.113549.1.9.16.1.48",
                "-in",
                "content",
                "-signer",
                "ee.pem",
                "-inkey",
                "ee.key",
                "-outform",
                "DER",
                "-out",
                "rsc",
            ],
        );
        let rsc = std::fs::read(self.dir.join("rsc")).unwrap();
        let mut out = format!("{head}rsc {}\n", STANDARD.encode(rsc));
        for name in ["ta", "ca"] {
            out += &format!("cert {}\n", STANDARD.encode(der(&self.dir, name)));
        }
        out.into_bytes()
    }
}

impl Drop for Rpki {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
// Verifies [@ANCHOR: hams_net_delegation_proof_refusal]
// Verifies [@ANCHOR: hams_net_delegation_proof_prefix_range]
// Verifies [@ANCHOR: hams_net_delegation_proof_within]
// Verifies [@ANCHOR: hams_net_delegation_proof_verify]
fn a_valid_chain_verifies_and_the_wrong_block_or_text_does_not() {
    let r = Rpki::new("valid", "IPv6:2001:db8::/32");
    let tals = [r.tal.as_str()];
    let good = head("2001:db8:1::/48", "K1ABC");
    let v = verify(&r.record(&good, &good), &tals, &[], now()).unwrap();
    assert_eq!(v.delegation.proof, Proof::Rpki { depth: 1 });
    assert_eq!(v.delegation.issuer, "K1ABC");
    assert_eq!(
        v.delegation.prefix,
        Prefix::parse("2001:db8:1::/48").unwrap()
    );
    let out = head("2001:db9::/48", "K1ABC");
    assert_eq!(
        verify(&r.record(&out, &out), &tals, &[], now()),
        Err(Refusal::OutOfResources)
    );
    let other = head("2001:db8:1::/48", "N0CALL");
    assert_eq!(
        verify(&r.record(&other, &good), &tals, &[], now()),
        Err(Refusal::NotListed)
    );
    assert_eq!(
        verify(&r.record(&good, &good), &RIR_TALS, &[], now()),
        Err(Refusal::BadChain)
    );
}

#[test]
// Verifies [@ANCHOR: hams_net_delegation_proof_chain]
fn a_certificate_claiming_more_than_its_issuer_holds_is_refused() {
    let r = Rpki::new("over", "IPv6:2001::/16");
    let good = head("2001:db8:1::/48", "K1ABC");
    let got = verify(&r.record(&good, &good), &[r.tal.as_str()], &[], now());
    assert_eq!(got, Err(Refusal::OutOfResources));
}

#[test]
// Verifies [@ANCHOR: hams_net_delegation_proof_record]
fn an_anchor_approval_verifies_only_under_a_pinned_key() {
    let anchor = SigningKey::from_slice(&[9; 32]).unwrap();
    let mut pinned = [0u8; 65];
    pinned.copy_from_slice(anchor.verifying_key().to_sec1_point(false).as_bytes());
    let text = head("44.0.0.0/24", "K1ABC");
    let sig: Signature = anchor.sign(text.as_bytes());
    let record = format!(
        "{text}anchor {}\n",
        STANDARD.encode(sig.to_der().as_bytes())
    );
    let v = verify(record.as_bytes(), &RIR_TALS, &[pinned], 0).unwrap();
    assert_eq!(v.delegation.proof, Proof::Anchor);
    assert_eq!(
        verify(record.as_bytes(), &RIR_TALS, &[], 0),
        Err(Refusal::BadAnchor)
    );
    let changed = record.replace("/24", "/16");
    assert_eq!(
        verify(changed.as_bytes(), &RIR_TALS, &[pinned], 0),
        Err(Refusal::BadAnchor)
    );
    assert_eq!(
        verify(text.as_bytes(), &RIR_TALS, &[pinned], 0),
        Err(Refusal::Malformed)
    );
}
