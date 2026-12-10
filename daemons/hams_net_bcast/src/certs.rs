//! The certificate store of a node's link-state daemon (HAM-0024 section 5): which certificate may sign which routing message. A
//! certificate counts when it chains to a pinned root, is on no CRL (the CRLs must be signed by that root), and carries the callsign
//! the channel names. Validity dates are not checked here: the envelope check does it at `issued_at`. A signer's certificate is
//! presented in the message itself (`Message::chain`, HAM-0006) and checked to the node's pinned roots; nothing is published or fetched
//! ahead. Intermediate CA certificates the node holds only help build the chain. The relay issuer keys sign the `hams.com` channels
//! and are pinned by their key.

use crate::lsdb::MemberKey;
use crate::{sha256, Message, Signer};
use openssl::asn1::{Asn1Object, Asn1ObjectRef, Asn1Time, Asn1TimeRef};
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

/// DER prefix of a P-256 SubjectPublicKeyInfo holding an uncompressed point.
const SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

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

// [@ANCHOR: hams_net_certs_is_callsign_oid]
/// Whether a Subject attribute type is [`CALLSIGN_OID`]. Once anything in the process registers the OID with a name (`Nid::create`, an
/// OpenSSL config `oid_section`), `to_string` gives the name and not the dotted form, so the registered nid is compared first.
pub(crate) fn is_callsign_oid(o: &Asn1ObjectRef) -> bool {
    match Asn1Object::from_str(CALLSIGN_OID) {
        Ok(want) if want.nid() != Nid::UNDEF => o.nid() == want.nid(),
        _ => o.to_string() == CALLSIGN_OID,
    }
}

// [@ANCHOR: hams_net_certs_unix]
/// Unix seconds of an ASN.1 time (0 before 1970).
fn unix(t: &Asn1TimeRef) -> Option<u64> {
    let d = Asn1Time::from_unix(0).ok()?.diff(t).ok()?;
    u64::try_from(i64::from(d.days) * 86400 + i64::from(d.secs)).ok()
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
/// The callsign in the Subject, upper case; `None` when there is not exactly one.
fn callsign(c: &X509) -> Option<String> {
    let mut v = c
        .subject_name()
        .entries()
        .filter(|e| is_callsign_oid(e.object()))
        .map(|e| String::from_utf8_lossy(e.data().as_slice()).to_ascii_uppercase());
    let one = v.next()?;
    v.next().is_none().then_some(one)
}

impl CertStore {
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
        let issuers = issuer_keys
            .iter()
            .map(|k| {
                let mut spki = SPKI_PREFIX.to_vec();
                spki.extend_from_slice(k);
                (
                    sha256(&spki),
                    Signer {
                        serial: vec![0],
                        not_before: 0,
                        not_after: u64::MAX,
                        public_key: k.to_vec(),
                        callsign: "HAMS.COM".to_string(),
                    },
                )
            })
            .collect();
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
    /// The key and `notBefore` of a member certificate named by its fingerprint in hex (an `attach` line): one presented in an earlier
    /// message's chain (kept in memory) that still chains to a pinned root and is not revoked.
    pub fn member_key(&self, fp_hex: &str) -> Option<MemberKey> {
        if fp_hex.len() != 64 || !fp_hex.is_ascii() {
            return None;
        }
        let mut fp = [0u8; 32];
        for (i, b) in fp.iter_mut().enumerate() {
            *b = u8::from_str_radix(&fp_hex[2 * i..2 * i + 2], 16).ok()?;
        }
        let der = self.seen.borrow().get(&fp)?.clone();
        let c = self.trusted(&der, &[])?;
        callsign(&c)?;
        let key = VerifyingKey::from_sec1_bytes(&sec1(&c)?).ok()?;
        Some((key, unix(c.not_before())?))
    }
}
