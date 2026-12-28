//! The proof of a delegation record (HAM-0024 section 8): an RPKI Signed Checklist (RFC 9323) whose certificate chain ends at
//! one of the five RIR trust anchor locators shipped here, or a trust anchor's signature. No network at run time, so no CRL or
//! manifest is read (design note "Third-party address blocks"); a certificate stops counting after its `notAfter`.
//!
//! The record is one file of text lines. The first four are the signed part; the proof lines follow.
//!
//! ```text
//! hamlink-delegation 1
//! prefix 2001:db8::/48
//! issuer K1ABC
//! key <130 hex digits: the issuer's P-256 public key, SEC1 uncompressed>
//! rsc <base64 DER of an RSC that lists the SHA-256 of the four lines above>
//! cert <base64 DER of a CA certificate> (one line each: the trust anchor and every CA down to the RSC's issuer)
//! ```
//!
//! Instead of `rsc` and `cert`, one `anchor <base64 DER ECDSA-SHA256 signature>` line carries a trust anchor's approval.

use crate::certs::{extension, oid_text, tlv};
use crate::delegation::{Delegation, Proof};
use crate::routing::Prefix;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use openssl::cms::{CMSOptions, CmsContentInfo};
use openssl::x509::X509;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use std::net::IpAddr;

/// The trust anchor locators of the five regional registries, as each publishes it (RFC 8630).
pub const RIR_TALS: [&str; 5] = [
    include_str!("tals/afrinic.tal"),
    include_str!("tals/apnic.tal"),
    include_str!("tals/arin.tal"),
    include_str!("tals/lacnic.tal"),
    include_str!("tals/ripe.tal"),
];

const OID_SIGNED_DATA: &str = "1.2.840.113549.1.7.2";
const OID_CHECKLIST: &str = "1.2.840.113549.1.9.16.1.48";
const OID_SHA256: &str = "2.16.840.1.101.3.4.2.1";
const OID_IP_BLOCKS: &str = "1.3.6.1.5.5.7.1.7";
const OID_BASIC_CONSTRAINTS: &str = "2.5.29.19";
/// CA certificates a proof may carry (real chains have four or five).
const MAX_CERTS: usize = 10;
/// A record is at most this many bytes.
pub const MAX_RECORD: usize = 64 << 10;

// [@ANCHOR: hams_net_delegation_proof_refusal]
/// Why a delegation record is not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The record is not the text described in the module documentation.
    Malformed,
    /// The signed object is not a well formed, correctly signed checklist.
    BadChecklist,
    /// The certificates do not lead from the signer to a trust anchor, or one of them has expired.
    BadChain,
    /// The block is not inside the resources of the signer, or a certificate claims more than the one above it.
    OutOfResources,
    /// The checklist does not list this record.
    NotListed,
    /// The anchor signature is by none of the anchors' keys.
    BadAnchor,
}

// [@ANCHOR: hams_net_delegation_proof_record]
/// A record that verified: the delegation and the issuer's key, which signs the issuer's two lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    /// Block, issuer and proof, for the router.
    pub delegation: Delegation,
    /// SEC1 bytes of the issuer's P-256 key.
    pub key: [u8; 65],
}

/// Address ranges of one family, inclusive; IPv4 and IPv6 are kept apart by the flag.
type Ranges = Vec<(bool, u128, u128)>;

/// The content of one element with tag `tag`, and what follows it.
fn take(d: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (t, body, rest) = tlv(d)?;
    (t == tag).then_some((body, rest))
}

// [@ANCHOR: hams_net_delegation_proof_address]
/// An RFC 3779 address BIT STRING as the lowest (or, with `high`, the highest) address of the block it names.
fn address(bits: &[u8], v4: bool, high: bool) -> Option<u128> {
    let width = if v4 { 32u32 } else { 128 };
    let (&unused, bytes) = bits.split_first()?;
    if unused > 7 || bytes.len() > (width / 8) as usize || (bytes.is_empty() && unused != 0) {
        return None;
    }
    let len = bytes.len() as u32 * 8 - u32::from(unused);
    let mut full = [0u8; 16];
    full.get_mut(..bytes.len())?.copy_from_slice(bytes);
    let value = u128::from_be_bytes(full) >> (128 - width);
    let host = width - len;
    let mask = 1u128.checked_shl(host).map_or(u128::MAX, |b| b - 1);
    Some(if high { value | mask } else { value & !mask })
}

// [@ANCHOR: hams_net_delegation_proof_blocks]
/// RFC 3779 IPAddrBlocks: the ranges listed, and for each family marked `inherit` its flag.
fn ip_blocks(der: &[u8]) -> Option<(Ranges, Vec<bool>)> {
    let (mut families, _) = take(der, 0x30)?;
    let (mut ranges, mut inherit) = (Vec::new(), Vec::new());
    while !families.is_empty() {
        let (family, rest) = take(families, 0x30)?;
        families = rest;
        let (afi, choice) = take(family, 0x04)?;
        let v4 = match afi {
            [0, 1, ..] => true,
            [0, 2, ..] => false,
            _ => return None,
        };
        let (tag, mut list, _) = tlv(choice)?;
        match tag {
            0x05 => inherit.push(v4),
            0x30 => {
                while !list.is_empty() {
                    let (tag, item, rest) = tlv(list)?;
                    list = rest;
                    let (min, max) = match tag {
                        0x03 => (item, item),
                        0x30 => {
                            let (min, after) = take(item, 0x03)?;
                            (min, take(after, 0x03)?.0)
                        }
                        _ => return None,
                    };
                    ranges.push((v4, address(min, v4, false)?, address(max, v4, true)?));
                }
            }
            _ => return None,
        }
    }
    Some((ranges, inherit))
}

// [@ANCHOR: hams_net_delegation_proof_within]
/// Whether every range of `inner` lies inside one range of `outer` (RFC 3779 lists are merged, so one is enough).
fn within(inner: &[(bool, u128, u128)], outer: &[(bool, u128, u128)]) -> bool {
    inner
        .iter()
        .all(|&(f, a, b)| outer.iter().any(|&(g, c, d)| f == g && c <= a && b <= d))
}

// [@ANCHOR: hams_net_delegation_proof_prefix_range]
/// A prefix as a range.
fn prefix_range(p: &Prefix) -> (bool, u128, u128) {
    let (v4, low, width) = match p.addr {
        IpAddr::V4(a) => (true, u128::from(u32::from(a)), 32u32),
        IpAddr::V6(a) => (false, u128::from(a), 128),
    };
    let host = width - u32::from(p.len);
    let mask = 1u128.checked_shl(host).map_or(u128::MAX, |b| b - 1);
    (v4, low, low | mask)
}

// [@ANCHOR: hams_net_delegation_proof_checklist]
/// A checklist whose own signature verified: the signer's certificate, the resources it attests and the hashes it lists.
pub struct Checklist {
    signer: X509,
    resources: Ranges,
    /// The SHA-256 digests listed.
    pub hashes: Vec<Vec<u8>>,
}

// [@ANCHOR: hams_net_delegation_proof_certificate]
/// The one certificate inside a SignedData that holds a checklist and one signer.
fn signer_certificate(der: &[u8]) -> Option<&[u8]> {
    let (info, _) = take(der, 0x30)?;
    let (kind, after) = take(info, 0x06)?;
    if oid_text(kind) != OID_SIGNED_DATA {
        return None;
    }
    let (signed, _) = take(take(after, 0xA0)?.0, 0x30)?;
    let (_version, after) = take(signed, 0x02)?;
    let (_digests, after) = take(after, 0x31)?;
    let (encapsulated, after) = take(after, 0x30)?;
    if oid_text(take(encapsulated, 0x06)?.0) != OID_CHECKLIST {
        return None;
    }
    let (certs, mut after) = take(after, 0xA0)?;
    if let Some((_crls, rest)) = take(after, 0xA1) {
        after = rest;
    }
    let (signers, _) = take(after, 0x31)?;
    let (_, _, more_signers) = tlv(signers)?;
    let (tag, _, more_certs) = tlv(certs)?;
    (tag == 0x30 && more_certs.is_empty() && more_signers.is_empty()).then_some(certs)
}

// [@ANCHOR: hams_net_delegation_proof_content]
/// The eContent of RFC 9323 section 4: version 0, IP resources, SHA-256 and the list.
fn content(der: &[u8]) -> Option<(Ranges, Vec<Vec<u8>>)> {
    // version is DEFAULT 0, so DER leaves it out and the first element is the resources
    let (body, _) = take(der, 0x30)?;
    let (mut block, after) = take(body, 0x30)?;
    if let Some((_asns, rest)) = take(block, 0xA0) {
        block = rest;
    }
    let (ip, _) = take(block, 0xA1)?;
    let (resources, inherit) = ip_blocks(ip)?;
    if !inherit.is_empty() {
        return None;
    }
    let (algorithm, after) = take(after, 0x30)?;
    if oid_text(take(algorithm, 0x06)?.0) != OID_SHA256 {
        return None;
    }
    let (mut list, _) = take(after, 0x30)?;
    let mut hashes = Vec::new();
    while !list.is_empty() {
        let (mut entry, rest) = take(list, 0x30)?;
        list = rest;
        if let Some((_name, rest)) = take(entry, 0x16) {
            entry = rest;
        }
        hashes.push(take(entry, 0x04)?.0.to_vec());
    }
    Some((resources, hashes))
}

// [@ANCHOR: hams_net_delegation_proof_read_checklist]
/// Parse an RSC and check its CMS signature against the certificate it carries.
pub fn read_checklist(der: &[u8]) -> Result<Checklist, Refusal> {
    let bad = Refusal::BadChecklist;
    let signer = X509::from_der(signer_certificate(der).ok_or(bad)?).map_err(|_| bad)?;
    let mut cms = CmsContentInfo::from_der(der).map_err(|_| bad)?;
    let mut out = Vec::new();
    // the certificate chain is judged by `chain_depth`; here only the signature over the content
    cms.verify(
        None,
        None,
        None,
        Some(&mut out),
        CMSOptions::NO_SIGNER_CERT_VERIFY | CMSOptions::BINARY,
    )
    .map_err(|_| bad)?;
    let (resources, hashes) = content(&out).ok_or(bad)?;
    Ok(Checklist {
        signer,
        resources,
        hashes,
    })
}

// [@ANCHOR: hams_net_delegation_proof_spki]
/// The SubjectPublicKeyInfo of a trust anchor locator: the base64 after the comments and URIs.
fn tal_key(tal: &str) -> Option<Vec<u8>> {
    let b64: String = tal
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && !l.contains("://"))
        .collect();
    STANDARD.decode(b64).ok().filter(|k| !k.is_empty())
}

// [@ANCHOR: hams_net_delegation_proof_is_ca]
/// Whether basicConstraints says CA.
fn is_ca(c: &X509) -> bool {
    extension(c, OID_BASIC_CONSTRAINTS)
        .and_then(|v| take(&v, 0x30).and_then(|(b, _)| take(b, 0x01).map(|(x, _)| x != [0])))
        .unwrap_or(false)
}

// [@ANCHOR: hams_net_delegation_proof_signed_by]
/// Whether `issuer` names and signed `child`.
fn signed_by(child: &X509, issuer: &X509) -> bool {
    let names = child
        .issuer_name()
        .to_der()
        .ok()
        .zip(issuer.subject_name().to_der().ok());
    names.is_some_and(|(a, b)| a == b)
        && issuer
            .public_key()
            .is_ok_and(|k| child.verify(&k).unwrap_or(false))
}

// [@ANCHOR: hams_net_delegation_proof_chain]
/// Walk from the signer up to a certificate whose key a locator names; check signatures, expiry at `now`, CA flags and that no
/// certificate claims more than the one above it (RFC 3779). The result is the number of certificates between the trust
/// anchor and the signer, and the signer's resources.
fn chain(signer: &X509, cas: &[X509], tals: &[&str], now: u64) -> Result<(u8, Ranges), Refusal> {
    let anchors: Vec<Vec<u8>> = tals.iter().filter_map(|t| tal_key(t)).collect();
    let now = openssl::asn1::Asn1Time::from_unix(i64::try_from(now).unwrap_or(i64::MAX))
        .map_err(|_| Refusal::BadChain)?;
    let current = |c: &X509| c.not_after() >= now;
    let mut path = vec![signer];
    loop {
        let top = path.last().copied().ok_or(Refusal::BadChain)?;
        let key = top.public_key().and_then(|k| k.public_key_to_der());
        let anchored = key.is_ok_and(|k| anchors.contains(&k));
        if anchored && path.len() > 1 && signed_by(top, top) {
            break;
        }
        if path.len() > MAX_CERTS {
            return Err(Refusal::BadChain);
        }
        let next = cas
            .iter()
            .find(|c| is_ca(c) && current(c) && !path.contains(c) && signed_by(top, c))
            .ok_or(Refusal::BadChain)?;
        path.push(next);
    }
    if !path.iter().all(|c| current(c)) {
        return Err(Refusal::BadChain);
    }
    let mut held: Ranges = Vec::new();
    for (i, c) in path.iter().enumerate().rev() {
        let (ranges, inherit) = match extension(c, OID_IP_BLOCKS) {
            Some(v) => ip_blocks(&v).ok_or(Refusal::OutOfResources)?,
            None => (Vec::new(), Vec::new()),
        };
        let top = i + 1 == path.len();
        // the anchor has no one to inherit from, and RFC 9323 forbids inherit in the signer
        if !inherit.is_empty() && (top || i == 0) {
            return Err(Refusal::OutOfResources);
        }
        if !top && !within(&ranges, &held) {
            return Err(Refusal::OutOfResources);
        }
        let inherited = held.iter().filter(|r| inherit.contains(&r.0)).copied();
        held = ranges.iter().copied().chain(inherited).collect();
    }
    let depth = u8::try_from(path.len() - 2).map_err(|_| Refusal::BadChain)?;
    Ok((depth, held))
}

// [@ANCHOR: hams_net_delegation_proof_verify_checklist]
/// RFC 9323 section 5: the checklist's signer chains to a locator of `tals`, what it attests is inside the signer's
/// resources, and `prefix` is inside what it attests. Returns the chain depth.
pub fn checklist_depth(
    list: &Checklist,
    cas: &[X509],
    tals: &[&str],
    prefix: &Prefix,
    now: u64,
) -> Result<u8, Refusal> {
    let (depth, held) = chain(&list.signer, cas, tals, now)?;
    if !within(&list.resources, &held) || !within(&[prefix_range(prefix)], &list.resources) {
        return Err(Refusal::OutOfResources);
    }
    Ok(depth)
}

/// The words after `key ` on the line.
fn value<'a>(line: Option<&'a str>, key: &str) -> Result<&'a str, Refusal> {
    line.and_then(|l| l.strip_prefix(key))
        .and_then(|l| l.strip_prefix(' '))
        .filter(|v| !v.is_empty() && !v.contains(char::is_whitespace))
        .ok_or(Refusal::Malformed)
}

// [@ANCHOR: hams_net_delegation_proof_verify]
/// Verify a delegation record. `tals` are the trust anchor locators ([`RIR_TALS`] on a router), `anchors` the keys whose
/// approval counts, `now` the clock in unix seconds.
pub fn verify(
    record: &[u8],
    tals: &[&str],
    anchors: &[[u8; 65]],
    now: u64,
) -> Result<Verified, Refusal> {
    let bad = Refusal::Malformed;
    if record.len() > MAX_RECORD {
        return Err(bad);
    }
    let text = std::str::from_utf8(record).map_err(|_| bad)?;
    let mut lines = text.split_inclusive('\n');
    let signed_len: usize = lines.by_ref().take(4).map(str::len).sum();
    let (signed, proof) = text.split_at(signed_len);
    let mut head = signed.lines();
    if head.next() != Some("hamlink-delegation 1") {
        return Err(bad);
    }
    let prefix = Prefix::parse(value(head.next(), "prefix")?).ok_or(bad)?;
    let issuer = value(head.next(), "issuer")?;
    if issuer == "hams.com" {
        return Err(bad);
    }
    let hex = value(head.next(), "key")?;
    let key: [u8; 65] = crate::linkconf::issuer_keys(hex)
        .ok()
        .and_then(|k| k.first().copied())
        .ok_or(bad)?;
    VerifyingKey::from_sec1_bytes(&key).map_err(|_| bad)?;
    let (mut rsc, mut anchor, mut cas) = (None, None, Vec::new());
    for l in proof.lines().filter(|l| !l.is_empty()) {
        let (name, b64) = l.split_once(' ').ok_or(bad)?;
        let der = STANDARD.decode(b64).map_err(|_| bad)?;
        match name {
            "rsc" if rsc.is_none() => rsc = Some(der),
            "anchor" if anchor.is_none() => anchor = Some(der),
            "cert" if cas.len() < MAX_CERTS => cas.push(X509::from_der(&der).map_err(|_| bad)?),
            _ => return Err(bad),
        }
    }
    let proof = match (rsc, anchor) {
        (Some(rsc), None) => {
            let list = read_checklist(&rsc)?;
            let depth = checklist_depth(&list, &cas, tals, &prefix, now)?;
            if !list
                .hashes
                .iter()
                .any(|h| *h == crate::sha256(signed.as_bytes()))
            {
                return Err(Refusal::NotListed);
            }
            Proof::Rpki { depth }
        }
        (None, Some(sig)) if cas.is_empty() => {
            let sig = Signature::from_der(&sig).map_err(|_| Refusal::BadAnchor)?;
            let approved = anchors.iter().any(|a| {
                VerifyingKey::from_sec1_bytes(a)
                    .is_ok_and(|k| k.verify(signed.as_bytes(), &sig).is_ok())
            });
            if !approved {
                return Err(Refusal::BadAnchor);
            }
            Proof::Anchor
        }
        _ => return Err(bad),
    };
    Ok(Verified {
        delegation: Delegation {
            prefix,
            issuer: issuer.to_string(),
            proof,
        },
        key,
    })
}
