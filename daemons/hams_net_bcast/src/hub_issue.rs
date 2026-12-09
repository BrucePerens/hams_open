//! The hub operator's side of HAM-0026 (sections 3 and 4): sign a router certificate with the hub certificate key, and read the facts
//! [`crate::hub_cert::accept_hub_issued`] needs from a router certificate and the hub certificate above it. Offline: nothing here
//! reaches a network.

use crate::certs::CALLSIGN_OID;
use crate::hub_cert::HubIssued;
use crate::routing::Prefix;
use openssl::asn1::{Asn1Integer, Asn1Object, Asn1OctetString, Asn1Time};
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKeyRef, Private, Public};
use openssl::stack::Stack;
use openssl::x509::extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage};
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::verify::X509VerifyFlags;
use openssl::x509::{X509Extension, X509NameBuilder, X509StoreContext, X509};

/// Validity of a hub-issued router certificate (Bruce, 2026-12-09).
pub const ROUTER_CERT_DAYS: u64 = 90;
/// `notBefore` is this much before the hub's time, so a router whose view of the hub's time lags a little still accepts it.
const BACKDATE: u64 = 86_400;
/// DER of the policy arc and the hub-callsign extension (HAM-0008): `1.3.6.1.4.1.66926.2.5`, `.2.1`, `.1.7` (the arc is `2b 06 01 04 01 84 8a 6e`).
const ARC: [u8; 8] = [0x2b, 0x06, 0x01, 0x04, 0x01, 0x84, 0x8a, 0x6e];
const HUB_CALLSIGN_EXT_OID: &str = "1.3.6.1.4.1.66926.1.7";

/// Lower-case hex of a serial number, as `hamlink-hub-revoked` spells it.
pub fn serial_hex(s: &openssl::asn1::Asn1IntegerRef) -> Result<String, String> {
    let bn = s.to_bn().map_err(|e| e.to_string())?;
    Ok(bn
        .to_hex_str()
        .map_err(|e| e.to_string())?
        .to_ascii_lowercase())
}

// [@ANCHOR: hams_net_hub_issue_after_oid]
/// The DER bytes that follow `oid` (a full OBJECT IDENTIFIER encoding) in `der`, if it occurs.
fn after_oid(der: &[u8], tail: [u8; 2]) -> Option<&[u8]> {
    let mut want = vec![0x06, 0x0a];
    want.extend_from_slice(&ARC);
    want.extend_from_slice(&tail);
    der.windows(want.len())
        .position(|w| w == want.as_slice())
        .map(|at| &der[at + want.len()..])
}

// [@ANCHOR: hams_net_hub_issue_hub_callsign]
/// The hub callsign in the hub-callsign extension (`.1.7`, a UTF8String inside the extension's OCTET STRING).
pub fn hub_callsign(c: &X509) -> Option<String> {
    let der = c.to_der().ok()?;
    let mut rest = after_oid(&der, [0x01, 0x07])?;
    if rest.starts_with(&[0x01, 0x01, 0xff]) {
        rest = &rest[3..];
    }
    // OCTET STRING (len) { UTF8String (len) callsign }
    let [0x04, outer, 0x0c, inner, text @ ..] = rest else {
        return None;
    };
    (usize::from(*outer) == usize::from(*inner) + 2 && text.len() >= usize::from(*inner))
        .then(|| String::from_utf8(text[..usize::from(*inner)].to_vec()).ok())
        .flatten()
}

/// Whether the certificate carries the hub certificate policy `.2.5` (allowed to issue router certificates).
pub fn may_issue(c: &X509) -> bool {
    c.to_der()
        .ok()
        .is_some_and(|d| after_oid(&d, [0x02, 0x05]).is_some())
}

fn callsign_nid() -> Result<Nid, String> {
    Nid::create(CALLSIGN_OID, "callsign", "callsign").map_err(|e| e.to_string())
}

// [@ANCHOR: hams_net_hub_issue_router_cert]
/// A router certificate for `operator` (HAM-0026 section 3): end-entity, callsign in the Subject, policy `.2.1`, the hub's callsign in the
/// hub-callsign extension, valid [`ROUTER_CERT_DAYS`] days from `now` (the hub's clock, Unix seconds) but never past the hub certificate's own `notAfter`, signed by the hub certificate's
/// key. The operator's callsign is the hub operator's word, never read from the request. Refused when the hub certificate has expired at `now`, does not carry
/// the issuing policy, names no hub, or `hub_key` is not its key. Returns the certificate and its serial in lower-case hex.
pub fn issue_router_cert(
    hub_cert: &X509,
    hub_key: &PKeyRef<Private>,
    router_key: &PKeyRef<Public>,
    operator: &str,
    now: u64,
) -> Result<(X509, String), String> {
    if !crate::routing::valid_call(operator) {
        return Err(format!("{operator}: not a callsign"));
    }
    if !may_issue(hub_cert) {
        return Err(
            "the hub certificate does not carry the hub policy (1.3.6.1.4.1.66926.2.5)".into(),
        );
    }
    let hub = hub_callsign(hub_cert).ok_or("the hub certificate names no hub callsign")?;
    let hub_pub = hub_cert.public_key().map_err(|e| e.to_string())?;
    if !hub_pub.public_eq(hub_key) {
        return Err("the hub key is not the key of the hub certificate".into());
    }
    let e = |x: openssl::error::ErrorStack| x.to_string();
    let hub_end = {
        let epoch = Asn1Time::from_unix(0).map_err(e)?;
        let d = epoch.diff(hub_cert.not_after()).map_err(e)?;
        (i64::from(d.days) * 86_400 + i64::from(d.secs)).max(0) as u64
    };
    if now >= hub_end {
        return Err("the hub certificate has expired by the hub's clock".into());
    }
    let mut name = X509NameBuilder::new().map_err(e)?;
    name.append_entry_by_nid(callsign_nid()?, operator)
        .map_err(e)?;
    name.append_entry_by_text("CN", &format!("{operator} router"))
        .map_err(e)?;
    let name = name.build();
    let mut serial = [0u8; 16];
    openssl::rand::rand_bytes(&mut serial).map_err(e)?;
    serial[0] &= 0x7f;
    serial[0] |= 0x01; // positive, and never a short serial
    let serial = BigNum::from_slice(&serial).map_err(e)?;
    let serial = Asn1Integer::from_bn(&serial).map_err(e)?;
    let mut b = X509::builder().map_err(e)?;
    b.set_version(2).map_err(e)?;
    b.set_serial_number(&serial).map_err(e)?;
    b.set_subject_name(&name).map_err(e)?;
    b.set_issuer_name(hub_cert.subject_name()).map_err(e)?;
    b.set_pubkey(router_key).map_err(e)?;
    let at = |t: u64| Asn1Time::from_unix(i64::try_from(t).unwrap_or(i64::MAX)).map_err(e);
    let (nb, na) = (
        at(now.saturating_sub(BACKDATE))?,
        at((now + ROUTER_CERT_DAYS * 86_400).min(hub_end))?,
    );
    b.set_not_before(&nb).map_err(e)?;
    b.set_not_after(&na).map_err(e)?;
    b.append_extension(BasicConstraints::new().critical().build().map_err(e)?)
        .map_err(e)?;
    b.append_extension(
        KeyUsage::new()
            .critical()
            .digital_signature()
            .build()
            .map_err(e)?,
    )
    .map_err(e)?;
    b.append_extension(
        ExtendedKeyUsage::new()
            .server_auth()
            .client_auth()
            .build()
            .map_err(e)?,
    )
    .map_err(e)?;
    // The policy and the hub-callsign extension have no builder: their DER is written out (the callsign as a bare UTF8String, as hams.com's
    // relay CA writes it).
    let hub_len = u8::try_from(hub.len()).map_err(|_| "hub callsign too long")?;
    let mut callsign = vec![0x0c, hub_len];
    callsign.extend_from_slice(hub.as_bytes());
    let mut policy = vec![0x30, 0x0e, 0x30, 0x0c, 0x06, 0x0a];
    policy.extend_from_slice(&ARC);
    policy.extend_from_slice(&[0x02, 0x01]);
    for (oid, der) in [("2.5.29.32", policy), (HUB_CALLSIGN_EXT_OID, callsign)] {
        let oid = Asn1Object::from_str(oid).map_err(e)?;
        let der = Asn1OctetString::new_from_bytes(&der).map_err(e)?;
        b.append_extension(X509Extension::new_from_der(&oid, false, &der).map_err(e)?)
            .map_err(e)?;
    }
    b.sign(hub_key, MessageDigest::sha256()).map_err(e)?;
    let cert = b.build();
    let hex = serial_hex(cert.serial_number())?;
    Ok((cert, hex))
}

// [@ANCHOR: hams_net_hub_issue_read]
/// What a router reads from a router certificate and the hub certificate above it, for [`crate::hub_cert::accept_hub_issued`]:
/// the hub certificate chains (through `intermediates`) to the pinned `root`, and the router certificate's signature verifies under
/// the hub certificate's key (the hub certificate is not a CA in X.509 terms, so this is the check, not a chain build).
/// `member` is the operator's /60 from the grant list entry for the operator's callsign.
pub fn read_hub_issued(
    router: &X509,
    hub: &X509,
    intermediates: &[X509],
    root: &X509,
    member: Prefix,
) -> Result<HubIssued, String> {
    let e = |x: openssl::error::ErrorStack| x.to_string();
    let one = |c: &X509| -> Result<String, String> {
        let mut v = c
            .subject_name()
            .entries()
            .filter(|n| n.object().to_string() == CALLSIGN_OID)
            .map(|n| String::from_utf8_lossy(n.data().as_slice()).to_ascii_uppercase());
        match (v.next(), v.next()) {
            (Some(c), None) => Ok(c),
            _ => Err("the certificate has not exactly one callsign".into()),
        }
    };
    let time = |t: &openssl::asn1::Asn1TimeRef| -> Result<u64, String> {
        let epoch = Asn1Time::from_unix(0).map_err(e)?;
        let d = epoch.diff(t).map_err(e)?;
        Ok((i64::from(d.days) * 86_400 + i64::from(d.secs)).max(0) as u64)
    };
    let mut store = X509StoreBuilder::new().map_err(e)?;
    store.add_cert(root.clone()).map_err(e)?;
    store.set_flags(X509VerifyFlags::NO_CHECK_TIME).map_err(e)?;
    let store = store.build();
    let mut chain = Stack::new().map_err(e)?;
    for c in intermediates {
        chain.push(c.clone()).map_err(e)?;
    }
    let mut ctx = X509StoreContext::new().map_err(e)?;
    // The hub certificate is valid at hams.com's clock, which the router may not have: its time is the hub's (HAM-0026 Decided 1), so
    // only the chain and signatures are checked here.
    let hub_chain = ctx
        .init(&store, hub, &chain, |c| c.verify_cert())
        .map_err(e)?;
    let router_ok = hub
        .public_key()
        .and_then(|k| router.verify(&k))
        .map_err(e)?;
    Ok(HubIssued {
        operator: one(router)?,
        router_serial: serial_hex(router.serial_number())?,
        router_hub: hub_callsign(router).ok_or("the router certificate names no hub")?,
        router_not_before: time(router.not_before())?,
        router_not_after: time(router.not_after())?,
        hub_serial: serial_hex(hub.serial_number())?,
        hub_names: hub_callsign(hub).ok_or("the hub certificate names no hub")?,
        hub_policy_issues: may_issue(hub),
        chain_ok: hub_chain && router_ok,
        member,
    })
}
