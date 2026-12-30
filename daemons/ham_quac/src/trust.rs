//! Who is trusted: the roots and operating authorities of HAM-0008, the revocation lists held, and the check of a certificate chain at the
//! verifier's own time (HAM-0030 section 4 rules 2, 6 and 8). The time a signer writes in a hello is never used here.

use crate::crypto::sha256;
use openssl::asn1::{Asn1Object, Asn1Time, Asn1TimeRef};
use openssl::nid::Nid;
use openssl::stack::Stack;
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::verify::X509VerifyFlags;
use openssl::x509::{X509Crl, X509StoreContext, X509};
use p256::ecdsa::VerifyingKey;
use std::collections::HashSet;

/// Subject attribute holding the callsign (HAM-0008 section 1).
pub const CALLSIGN_OID: &str = "1.3.6.1.4.1.66926.1.1";

// [@ANCHOR: ham_quac_cert_id]
/// One certificate of a chain as a revocation list names it: (DER of the issuer name, serial number).
pub type CertId = (Vec<u8>, Vec<u8>);

// [@ANCHOR: ham_quac_chain_status]
/// What a verified chain leaves behind: enough to judge it again later without the chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainStatus {
    /// Every certificate of the verified path, the root included.
    pub ids: Vec<CertId>,
    /// The earliest expiry (Unix seconds) of any certificate of the path.
    pub not_after: u64,
}

// [@ANCHOR: ham_quac_verified_chain]
/// A chain that passed [`Trust::verify`].
#[derive(Clone, Debug)]
pub struct Verified {
    /// The callsign inside the end certificate, upper case.
    pub callsign: String,
    /// The P-256 key of the end certificate.
    pub key: VerifyingKey,
    /// The first 8 bytes of the SHA-256 of the end certificate.
    pub fp: [u8; 8],
    /// Serials and expiry of the path.
    pub status: ChainStatus,
}

// [@ANCHOR: ham_quac_chain_refused]
/// Why a chain was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not DER, or not a P-256 key.
    Malformed,
    /// No path to a root, or a certificate of the path is expired or not yet valid at the verifier's time.
    Untrusted,
    /// A certificate of the path is on a revocation list held.
    Revoked,
    /// The Subject holds no callsign, or more than one (HAM-0008 section 9).
    NoCallsign,
}

// [@ANCHOR: quac_trust_short_fp]
/// The short fingerprint of section 1: the first 8 bytes of the SHA-256 of a certificate.
pub fn short_fp(der: &[u8]) -> [u8; 8] {
    let mut f = [0u8; 8];
    f.copy_from_slice(&sha256(der)[..8]);
    f
}

// [@ANCHOR: ham_quac_trust]
/// The roots, the intermediate certificates on hand and the revoked certificates.
pub struct Trust {
    roots: Vec<X509>,
    inter: Vec<X509>,
    revoked: HashSet<CertId>,
    epoch: u64,
}

fn unix(t: &Asn1TimeRef) -> Option<u64> {
    // the epoch from text: `from_unix` passes a 32-bit `time_t` to a 64-bit one on 32-bit musl
    let d = Asn1Time::from_str("19700101000000Z").ok()?.diff(t).ok()?;
    u64::try_from(i64::from(d.days) * 86400 + i64::from(d.secs)).ok()
}

// [@ANCHOR: quac_trust_callsign]
fn callsign(c: &X509) -> Option<String> {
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

fn cert_id(c: &X509) -> Option<CertId> {
    Some((
        c.issuer_name().to_der().ok()?,
        c.serial_number().to_bn().ok()?.to_vec(),
    ))
}

impl Trust {
    /// From PEM bundles of the pinned roots and of the intermediate certificates on hand. No revocation list is held, so nothing is revoked.
    pub fn new(roots: &[u8], intermediates: &[u8]) -> Result<Trust, String> {
        Ok(Trust {
            roots: X509::stack_from_pem(roots).map_err(|e| format!("roots: {e}"))?,
            inter: X509::stack_from_pem(intermediates)
                .map_err(|e| format!("intermediates: {e}"))?,
            revoked: HashSet::new(),
            epoch: 0,
        })
    }

    // [@ANCHOR: quac_trust_add_crl]
    /// Take in one revocation list (PEM) when a root or an intermediate on hand signed it; otherwise it is ignored. Returns whether it was
    /// taken. A taken list raises [`Trust::epoch`], and the caches judge their entries again.
    pub fn add_crl_pem(&mut self, pem: &[u8]) -> bool {
        let Ok(crl) = X509Crl::from_pem(pem) else {
            return false;
        };
        let Ok(issuer) = crl.issuer_name().to_der() else {
            return false;
        };
        let signed = self.roots.iter().chain(self.inter.iter()).any(|r| {
            r.subject_name().to_der().is_ok_and(|n| n == issuer)
                && r.public_key()
                    .is_ok_and(|k| crl.verify(&k).unwrap_or(false))
        });
        if !signed {
            return false;
        }
        for r in crl.get_revoked().into_iter().flatten() {
            if let Some(s) = r.serial_number().to_bn().ok().map(|b| b.to_vec()) {
                self.revoked.insert((issuer.clone(), s));
            }
        }
        self.epoch += 1;
        true
    }

    /// How many revocation lists have been taken in.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Whether any certificate of `ids` is on a list held.
    pub fn any_revoked(&self, ids: &[CertId]) -> bool {
        ids.iter().any(|i| self.revoked.contains(i))
    }

    // [@ANCHOR: quac_trust_verify]
    /// Check `chain` (the end certificate first, then the certificates above it that were sent) at the verifier's time `now`: a path to a
    /// pinned root with every certificate valid at `now`, none revoked, a P-256 key, and exactly one callsign in the Subject.
    pub fn verify(&self, chain: &[Vec<u8>], now: u64) -> Result<Verified, Refused> {
        let end_der = chain.first().ok_or(Refused::Malformed)?;
        let cert = X509::from_der(end_der).map_err(|_| Refused::Malformed)?;
        let ec = cert
            .public_key()
            .ok()
            .and_then(|k| k.ec_key().ok())
            .filter(|k| k.group().curve_name() == Some(Nid::X9_62_PRIME256V1))
            .ok_or(Refused::Malformed)?;
        let mut ctx = openssl::bn::BigNumContext::new().map_err(|_| Refused::Malformed)?;
        let sec1 = ec
            .public_key()
            .to_bytes(
                ec.group(),
                openssl::ec::PointConversionForm::UNCOMPRESSED,
                &mut ctx,
            )
            .map_err(|_| Refused::Malformed)?;
        let key = VerifyingKey::from_sec1_bytes(&sec1).map_err(|_| Refused::Malformed)?;
        let call = callsign(&cert).ok_or(Refused::NoCallsign)?;
        let mut b = X509StoreBuilder::new().map_err(|_| Refused::Untrusted)?;
        // OpenSSL is not given the time: `X509VerifyParam::set_time` takes `time_t`, 32 bits in the libc crate and 64 in OpenWrt's musl.
        // Only certificates valid at `now` take part, so it cannot build a path through an expired twin of a good one.
        let valid = |c: &X509| {
            unix(c.not_before()).is_some_and(|from| from <= now)
                && unix(c.not_after()).is_some_and(|until| now < until)
        };
        if !valid(&cert) {
            return Err(Refused::Untrusted);
        }
        for r in self.roots.iter().filter(|c| valid(c)) {
            b.add_cert(r.clone()).map_err(|_| Refused::Untrusted)?;
        }
        b.set_flags(X509VerifyFlags::NO_CHECK_TIME)
            .map_err(|_| Refused::Untrusted)?;
        let store = b.build();
        let mut above = Stack::new().map_err(|_| Refused::Untrusted)?;
        for c in self
            .inter
            .iter()
            .cloned()
            .chain(chain[1..].iter().filter_map(|d| X509::from_der(d).ok()))
            .filter(|c| valid(c))
        {
            above.push(c).map_err(|_| Refused::Untrusted)?;
        }
        let mut sc = X509StoreContext::new().map_err(|_| Refused::Untrusted)?;
        let path: Option<Vec<X509>> = sc
            .init(&store, &cert, &above, |c| {
                Ok(c.verify_cert()?
                    .then(|| {
                        c.chain()
                            .map(|ch| ch.iter().map(|x| x.to_owned()).collect())
                    })
                    .flatten())
            })
            .map_err(|_| Refused::Untrusted)?;
        let path = path.ok_or(Refused::Untrusted)?;
        let ids: Vec<CertId> = path.iter().filter_map(cert_id).collect();
        if ids.len() != path.len() {
            return Err(Refused::Malformed);
        }
        let not_after = path
            .iter()
            .filter_map(|c| unix(c.not_after()))
            .min()
            .ok_or(Refused::Malformed)?;
        if self.any_revoked(&ids) {
            return Err(Refused::Revoked);
        }
        Ok(Verified {
            callsign: call,
            key,
            fp: short_fp(end_der),
            status: ChainStatus { ids, not_after },
        })
    }

    // [@ANCHOR: quac_trust_status_ok]
    /// Whether a chain verified earlier is still acceptable at `now`: not past its earliest expiry and on no list held (HAM-0029 16.2).
    pub fn status_ok(&self, s: &ChainStatus, now: u64) -> bool {
        now < s.not_after && !self.any_revoked(&s.ids)
    }
}
