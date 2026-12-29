//! The certificate store of a node's link-state daemon (HAM-0024 section 5): which certificate may sign which routing message. A
//! certificate counts when it chains to a pinned root, is on no CRL (the CRLs must be signed by that root), and carries the callsign
//! the channel names. Validity dates are not checked here: the envelope check does it at `issued_at`. A signer's certificate is
//! presented in the message itself (`Message::chain`, HAM-0006) and checked to the node's pinned roots; nothing is published or fetched
//! ahead. Intermediate CA certificates the node holds only help build the chain. The relay issuer keys sign the `hams.com` channels
//! and are pinned by their key.

use crate::hub_cert::{
    accept_hub_issued, hub_time, parse_hub_revoked, Context, HubIssued, Refusal,
};
use crate::lsdb::MemberKey;
use crate::routing::{Grants, HubList, Prefix};
use crate::{sha256, Message, Signer};
use openssl::asn1::{Asn1Object, Asn1Time, Asn1TimeRef};
use openssl::bn::BigNumContext;
use openssl::ec::PointConversionForm;
use openssl::nid::Nid;
use openssl::stack::Stack;
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::verify::X509VerifyFlags;
use openssl::x509::{X509Crl, X509StoreContext, X509};
use p256::ecdsa::VerifyingKey;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Subject attribute holding the callsign (HAM-0008 section 1).
pub const CALLSIGN_OID: &str = "1.3.6.1.4.1.66926.1.1";

/// Extension holding the hub callsign of a hub certificate and of a hub-issued router certificate (HAM-0008, HAM-0026), a UTF8String.
pub const HUB_CALLSIGN_OID: &str = "1.3.6.1.4.1.66926.1.7";
/// Certificate policy of a hub certificate: it may issue router certificates (HAM-0026 section 3).
pub const HUB_POLICY_OID: &str = "1.3.6.1.4.1.66926.2.5";

// [@ANCHOR: hams_net_certs_store]
/// Roots, CRLs, the intermediate certificates on hand, the pinned relay issuer keys and the signer certificates presented so far.
pub struct CertStore {
    roots: Vec<X509>,
    /// (DER of the issuer name, serial): a CRL revokes only certificates its own issuer issued.
    revoked: HashSet<(Vec<u8>, Vec<u8>)>,
    certs: Vec<X509>,
    issuers: Vec<([u8; 32], Signer)>,
    /// DER of every certificate that arrived in a message chain and passed the check, by fingerprint (memory only, for `member_key`).
    seen: RefCell<HashMap<[u8; 32], Vec<u8>>>,
}

// No `Asn1Time::from_unix`: it passes `libc::time_t`, which the libc crate makes 32 bits on 32-bit musl, while the musl that OpenWrt
// builds OpenSSL with has a 64-bit time_t. The value OpenSSL would read is garbage, and after 2038 it would not fit at all. Times
// cross this boundary as text instead.

// [@ANCHOR: hams_net_certs_unix]
/// Unix seconds of an ASN.1 time (`None` before 1970).
pub(crate) fn unix(t: &Asn1TimeRef) -> Option<u64> {
    let d = Asn1Time::from_str("19700101000000Z").ok()?.diff(t).ok()?;
    u64::try_from(i64::from(d.days) * 86400 + i64::from(d.secs)).ok()
}

// [@ANCHOR: hams_net_certs_asn1_at]
/// The ASN.1 time of Unix seconds, in the form RFC 5280 wants (UTCTime through 2049); `None` past the year 9999.
pub(crate) fn asn1_at(secs: u64) -> Option<Asn1Time> {
    if secs > 253_402_300_799 {
        return None;
    }
    // days to year, month, day: Howard Hinnant's civil_from_days, for days from 1970 on
    let z = secs / 86_400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    Asn1Time::from_str_x509(&format!("{year:04}{month:02}{day:02}{h:02}{m:02}{s:02}Z")).ok()
}

// [@ANCHOR: hams_net_certs_sec1]
/// The uncompressed SEC1 bytes of a certificate's P-256 key.
fn sec1(c: &X509) -> Option<Vec<u8>> {
    let k = c.public_key().ok()?.ec_key().ok()?;
    let mut ctx = BigNumContext::new().ok()?;
    let b = k
        .public_key()
        .to_bytes(k.group(), PointConversionForm::UNCOMPRESSED, &mut ctx)
        .ok()?;
    (b.len() == 65).then_some(b)
}

// [@ANCHOR: hams_net_certs_callsign]
/// The callsign in the Subject, upper case; `None` when there is not exactly one. Once anything in the process registers the OID by
/// name (`Nid::create`, an OpenSSL config `oid_section`), `to_string` gives the name, not the dotted form: the registered nid is compared.
pub(crate) fn callsign(c: &X509) -> Option<String> {
    let want = Asn1Object::from_str(CALLSIGN_OID).ok();
    let mut v = c
        .subject_name()
        .entries()
        .filter(|e| match &want {
            Some(w) if w.nid() != Nid::UNDEF => e.object().nid() == w.nid(),
            _ => e.object().to_string() == CALLSIGN_OID,
        })
        .map(|e| String::from_utf8_lossy(e.data().as_slice()).to_ascii_uppercase());
    let one = v.next()?;
    v.next().is_none().then_some(one)
}

// [@ANCHOR: hams_net_certs_tlv]
/// One DER element: (tag, content, rest).
pub(crate) fn tlv(d: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, d) = d.split_first()?;
    let (&l, d) = d.split_first()?;
    let (len, d) = if l < 0x80 {
        (usize::from(l), d)
    } else {
        let n = usize::from(l & 0x7f);
        if n == 0 || n > 3 || d.len() < n {
            return None;
        }
        let len = d[..n]
            .iter()
            .fold(0usize, |a, b| (a << 8) | usize::from(*b));
        (len, &d[n..])
    };
    (d.len() >= len).then(|| (tag, &d[..len], &d[len..]))
}

// [@ANCHOR: hams_net_certs_oid_text]
/// Dotted text of a DER OBJECT IDENTIFIER body.
pub(crate) fn oid_text(b: &[u8]) -> String {
    let mut arcs: Vec<u64> = Vec::new();
    let mut v: u64 = 0;
    for &x in b {
        v = (v << 7) | u64::from(x & 0x7f);
        if x & 0x80 == 0 {
            if arcs.is_empty() {
                let first = (v / 40).min(2);
                arcs.extend([first, v - first * 40]);
            } else {
                arcs.push(v);
            }
            v = 0;
        }
    }
    arcs.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

// [@ANCHOR: hams_net_certs_extension]
/// The content of the extension `want` (dotted OID) of a certificate: the bytes inside its OCTET STRING.
pub(crate) fn extension(c: &X509, want: &str) -> Option<Vec<u8>> {
    let der = c.to_der().ok()?;
    let (_, body, _) = tlv(&der)?;
    let (_, mut tbs, _) = tlv(body)?;
    while let Some((tag, ext_body, rest)) = tlv(tbs) {
        tbs = rest;
        if tag != 0xA3 {
            continue;
        }
        let (_, mut exts, _) = tlv(ext_body)?;
        while let Some((_, ext, more)) = tlv(exts) {
            exts = more;
            let Some((6, id, after)) = tlv(ext) else {
                continue;
            };
            if oid_text(id) != want {
                continue;
            }
            let value = match tlv(after) {
                Some((1, _, r)) => tlv(r),
                other => other,
            };
            if let Some((4, octets, _)) = value {
                return Some(octets.to_vec());
            }
        }
    }
    None
}

// [@ANCHOR: hams_net_certs_hub_callsign]
/// The hub callsign of the hub-callsign extension (UTF8String), upper case.
fn hub_callsign(c: &X509) -> Option<String> {
    let v = extension(c, HUB_CALLSIGN_OID)?;
    let (0x0c, s, _) = tlv(&v)? else {
        return None;
    };
    Some(String::from_utf8_lossy(s).to_ascii_uppercase())
}

// [@ANCHOR: hams_net_certs_has_policy]
/// Whether the certificatePolicies extension lists `want`.
fn has_policy(c: &X509, want: &str) -> bool {
    let Some(octets) = extension(c, "2.5.29.32") else {
        return false;
    };
    let Some((_, mut infos, _)) = tlv(&octets) else {
        return false;
    };
    while let Some((_, info, next)) = tlv(infos) {
        infos = next;
        if matches!(tlv(info), Some((6, p, _)) if oid_text(p) == want) {
            return true;
        }
    }
    false
}

// [@ANCHOR: hams_net_certs_hex_serial]
/// Serial number, lower-case hex without leading zeros (as `revoked` lines of `hamlink-hub-revoked` write it).
fn hex_serial(c: &X509) -> Option<String> {
    let h = c
        .serial_number()
        .to_bn()
        .ok()?
        .to_hex_str()
        .ok()?
        .to_ascii_lowercase();
    Some(h)
}

// [@ANCHOR: hams_net_certs_admission]
/// What a router knows when it judges a hub-issued router certificate.
pub struct HubAdmission<'a> {
    /// The hub the router peers with.
    pub attached_hub: &'a str,
    /// The hub list the router holds.
    pub list: &'a HubList,
    /// The grant lists the router holds.
    pub grants: &'a Grants,
    /// The operator's /60 (the router's address block).
    pub member: Prefix,
    /// The bytes of the hub's `hamlink-hub-revoked` file when the router holds one; none held means nothing is revoked.
    pub hub_revoked: Option<&'a [u8]>,
    /// Every broadcast message the router holds: the hub's time comes from them.
    pub messages: &'a [Message],
    /// The router's own clock when it has a reliable one; `None` takes the hub's time from its signed messages.
    pub now: Option<u64>,
}

impl CertStore {
    // [@ANCHOR: hams_net_certs_accept_hub_router]
    /// Whether to accept a hub-issued router certificate (HAM-0026 section 4): read the X.509 facts of `router` and of the hub certificate
    /// `hub` (DER), take `chain_ok` from this store (the hub certificate chains to a pinned root and is on no CRL, the router certificate
    /// verifies under the hub certificate's key), and let [`accept_hub_issued`] decide. With no clock the hub's time is the `issued_at`
    /// of the hub's latest message; with neither, validity cannot hold. A bad `hamlink-hub-revoked` file counts as not held.
    pub fn accept_hub_router(
        &self,
        router: &[u8],
        hub: &[u8],
        a: &HubAdmission,
    ) -> Result<(), Refusal> {
        let (Ok(r), Ok(h)) = (X509::from_der(router), X509::from_der(hub)) else {
            return Err(Refusal::ChainFailed);
        };
        let facts = (|| {
            let chain_ok = self.trusted(hub, &[]).is_some()
                && h.public_key()
                    .ok()
                    .is_some_and(|k| r.verify(&k).unwrap_or(false));
            Some(HubIssued {
                operator: callsign(&r)?,
                router_serial: hex_serial(&r)?,
                router_hub: hub_callsign(&r)?,
                router_not_before: unix(r.not_before())?,
                router_not_after: unix(r.not_after())?,
                hub_serial: hex_serial(&h)?,
                hub_names: hub_callsign(&h)?,
                hub_policy_issues: has_policy(&h, HUB_POLICY_OID),
                chain_ok,
                member: a.member,
            })
        })()
        .ok_or(Refusal::ChainFailed)?;
        let revoked = a.hub_revoked.and_then(|b| parse_hub_revoked(b).ok());
        let time = a
            .now
            .or_else(|| hub_time(a.messages, &facts.router_hub))
            .unwrap_or(u64::MAX);
        // the chain check runs without a clock, so the hub certificate's own dates are judged here, at the same time as the router's
        let hub_valid = unix(h.not_before())
            .zip(unix(h.not_after()))
            .is_some_and(|(from, to)| (from..=to).contains(&time));
        accept_hub_issued(
            &Context {
                attached_hub: a.attached_hub,
                list: a.list,
                grants: a.grants,
                hub_revoked: revoked.as_ref(),
                relay_revoked: None,
                hub_time: time,
            },
            &facts,
        )?;
        if hub_valid {
            Ok(())
        } else {
            Err(Refusal::NotValidAtHubTime)
        }
    }

    // [@ANCHOR: hams_net_certs_cert_callsign]
    /// The callsign in the Subject of the certificate (DER), upper case.
    pub fn cert_callsign(&self, der: &[u8]) -> Option<String> {
        callsign(&X509::from_der(der).ok()?)
    }

    // [@ANCHOR: hams_net_certs_new]
    /// From PEM bundles: pinned roots, CRLs (one PEM block each, kept only when a root or an intermediate on hand signed them; none held means nothing is
    /// revoked), intermediate certificates on hand, and the relay issuer public keys (SEC1, 65 bytes).
    pub fn new(
        roots: &[u8],
        crls: &[u8],
        certs: &[u8],
        issuer_keys: &[[u8; 65]],
    ) -> Result<Self, String> {
        let roots = X509::stack_from_pem(roots).map_err(|e| format!("roots: {e}"))?;
        let certs = X509::stack_from_pem(certs).map_err(|e| format!("certificates: {e}"))?;
        let mut revoked = HashSet::new();
        for block in String::from_utf8_lossy(crls).split_inclusive("-----END X509 CRL-----") {
            let Ok(crl) = X509Crl::from_pem(block.as_bytes()) else {
                continue;
            };
            // an operating CA signs its CRL: the pinned roots and the intermediates on hand may; only the roots anchor a chain
            let Ok(issuer) = crl.issuer_name().to_der() else {
                continue;
            };
            // the signer must be the CA the list names as its issuer (RFC 5280)
            let signed = roots.iter().chain(certs.iter()).any(|r| {
                r.subject_name().to_der().is_ok_and(|n| n == issuer)
                    && r.public_key()
                        .is_ok_and(|k| crl.verify(&k).unwrap_or(false))
            });
            if !signed {
                continue;
            }
            for r in crl.get_revoked().into_iter().flatten() {
                if let Some(s) = r.serial_number().to_bn().ok().map(|b| b.to_vec()) {
                    revoked.insert((issuer.clone(), s));
                }
            }
        }
        let issuers = issuer_keys.iter().map(crate::issuer_signer).collect();
        Ok(CertStore {
            roots,
            revoked,
            certs,
            issuers,
            seen: RefCell::new(HashMap::new()),
        })
    }

    // [@ANCHOR: hams_net_certs_inherit]
    /// Take over the signer certificates the old store has seen, so a reload of the files does not forget them.
    pub fn inherit(&self, old: &CertStore) {
        let mut mine = self.seen.borrow_mut();
        for (f, d) in old.seen.borrow().iter() {
            mine.entry(*f).or_insert_with(|| d.clone());
        }
    }

    // [@ANCHOR: hams_net_certs_trusted]
    /// The certificate (DER) when it chains to a pinned root through `presented` (the rest of the message's chain, untrusted) and the
    /// intermediates on hand, and neither it nor a certificate above it is revoked. Roots come only from the node's anchors.
    fn trusted(&self, der: &[u8], presented: &[Vec<u8>]) -> Option<X509> {
        let cert = X509::from_der(der).ok()?;
        let mut b = X509StoreBuilder::new().ok()?;
        for r in &self.roots {
            b.add_cert(r.clone()).ok()?;
        }
        b.set_flags(X509VerifyFlags::NO_CHECK_TIME).ok()?;
        let store = b.build();
        let mut chain = Stack::new().ok()?;
        for c in self
            .certs
            .iter()
            .cloned()
            .chain(presented.iter().filter_map(|d| X509::from_der(d).ok()))
        {
            chain.push(c).ok()?;
        }
        let mut ctx = X509StoreContext::new().ok()?;
        let ok = ctx
            .init(&store, &cert, &chain, |c| {
                let good = c.verify_cert()?;
                let clean = c.chain().is_none_or(|ch| {
                    ch.iter().all(|x| {
                        let key = x
                            .issuer_name()
                            .to_der()
                            .ok()
                            .zip(x.serial_number().to_bn().ok().map(|n| n.to_vec()));
                        !key.is_some_and(|k| self.revoked.contains(&k))
                    })
                });
                Ok(good && clean)
            })
            .ok()?;
        ok.then_some(cert)
    }

    // [@ANCHOR: hams_net_certs_signer]
    /// The signer of a message: for a `hams.com` channel the pinned issuer key its fingerprint names; for any other channel the
    /// certificate the message presents (first of its chain, hashing to `cert_fingerprint`) when it chains to a pinned root and its
    /// callsign is the channel's namespace. A message presenting no chain has no signer.
    pub fn signer(&self, m: &Message) -> Option<Signer> {
        if m.namespace == "hams.com" {
            return self
                .issuers
                .iter()
                .find(|(f, _)| *f == m.cert_fingerprint)
                .map(|(_, s)| s.clone());
        }
        let der = crate::signer_certificate(m)?;
        let c = self.trusted(der, &m.chain[1..])?;
        let call = callsign(&c)?;
        if call != m.namespace.to_ascii_uppercase() {
            return None;
        }
        self.seen
            .borrow_mut()
            .insert(m.cert_fingerprint, der.to_vec());
        Some(Signer {
            serial: c.serial_number().to_bn().ok()?.to_vec(),
            not_before: unix(c.not_before())?,
            not_after: unix(c.not_after())?,
            public_key: sec1(&c)?,
            callsign: call,
        })
    }

    // [@ANCHOR: hams_net_certs_member_key]
    /// The key, `notBefore` and callsign of a member certificate named by its fingerprint in hex (an `attach` line). The certificate is
    /// the first of `chain` (presented in-band with the statement, rest of the chain helps build the path) when it hashes to the
    /// fingerprint, else one presented in an earlier message's chain (kept in memory); either must chain to a pinned root and not be revoked.
    pub fn member_key(&self, fp_hex: &str, chain: &[Vec<u8>]) -> Option<MemberKey> {
        if fp_hex.len() != 64 || !fp_hex.is_ascii() {
            return None;
        }
        let mut fp = [0u8; 32];
        for (i, b) in fp.iter_mut().enumerate() {
            *b = u8::from_str_radix(&fp_hex[2 * i..2 * i + 2], 16).ok()?;
        }
        let (der, rest) = match chain.split_first() {
            Some((d, rest)) if sha256(d) == fp => (d.clone(), rest),
            _ => (self.seen.borrow().get(&fp)?.clone(), &[][..]),
        };
        let c = self.trusted(&der, rest)?;
        let call = callsign(&c)?;
        let key = VerifyingKey::from_sec1_bytes(&sec1(&c)?).ok()?;
        Some((key, unix(c.not_before())?, call))
    }
}

#[cfg(test)]
mod tests {
    use super::{asn1_at, unix};

    // Tests [@ANCHOR: hams_net_certs_asn1_at]
    #[test]
    fn times_round_trip_past_2038_and_stop_at_year_9999() {
        for (secs, text) in [
            (0, "Jan  1 00:00:00 1970 GMT"),
            (951_782_400 + 3_661, "Feb 29 01:01:01 2000 GMT"),
            (2_147_483_648, "Jan 19 03:14:08 2038 GMT"),
            (4_294_967_296, "Feb  7 06:28:16 2106 GMT"),
            (253_402_300_799, "Dec 31 23:59:59 9999 GMT"),
        ] {
            let t = asn1_at(secs);
            assert_eq!(t.as_ref().map(|t| t.to_string()).as_deref(), Some(text));
            assert_eq!(t.and_then(|t| unix(&t)), Some(secs));
        }
        assert!(asn1_at(253_402_300_800).is_none());
        assert!(asn1_at(u64::MAX).is_none());
    }
}
