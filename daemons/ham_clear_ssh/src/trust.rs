// SPDX-License-Identifier: AGPL-3.0-or-later
//! The certificate rules of HAM-0004 "Certificate checks", the same as `hams-ssh-certs` in openwrt/hams-ssh (without the
//! hub-issued router certificates of HAM-0026, which are refused).

use std::path::Path;

use pki_types::pem::PemObject;
use pki_types::{CertificateDer, CertificateRevocationListDer, UnixTime};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;
use webpki::{
    CertRevocationList, EndEntityCert, ExpirationPolicy, KeyUsage, OwnedCertRevocationList,
    RevocationOptionsBuilder, UnknownStatusPolicy,
};
use x509_parser::prelude::*;

use crate::Error;

const CALLSIGN_OID: &str = "1.3.6.1.4.1.66926.1.1";
const SWL_POLICY: &str = "1.3.6.1.4.1.66926.2.3";
/// The size limit of a presented chain (HAMS_CERT_MAX in the C implementation).
pub(crate) const MAX_CHAIN: usize = 8192;

// [@ANCHOR: ham_clear_ssh_role]
/// What the certificate must be allowed to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Client,
    Server,
}

// [@ANCHOR: ham_clear_ssh_peer]
/// A verified peer.
#[derive(Clone, Debug)]
pub struct Peer {
    /// The callsign in the certificate, such as `K6BP` or `K6BP/7`.
    pub callsign: String,
    /// The DNS names and IP addresses in the certificate.
    pub names: Vec<String>,
    /// The certificate's key, which the SSH handshake must prove possession of.
    pub key: PublicKey,
}

impl Peer {
    /// The SSH login name of this callsign: lower case, "/" replaced by "_".
    pub fn account(&self) -> String {
        account(&self.callsign)
    }
}

pub(crate) fn account(callsign: &str) -> String {
    callsign.to_ascii_lowercase().replace('/', "_")
}

// [@ANCHOR: ham_clear_ssh_cert]
pub(crate) struct Cert {
    pub(crate) callsign: String,
    pub(crate) names: Vec<String>,
    pub(crate) key: PublicKey,
}

fn valid_callsign(s: &str) -> bool {
    let parts: Vec<&str> = s.split('/').collect();
    parts.len() <= 3
        && parts.iter().all(|p| {
            (1..=8).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
        && s.bytes().any(|b| b.is_ascii_uppercase())
        && s.bytes().any(|b| b.is_ascii_digit())
}

impl Cert {
    // [@ANCHOR: ham_clear_ssh_cert_parse]
    /// The hams.com fields of one certificate. No chain check here.
    pub(crate) fn parse(der: &[u8]) -> Result<Cert, String> {
        let (_, cert) =
            X509Certificate::from_der(der).map_err(|e| format!("not a certificate: {e}"))?;
        let callsign = cert
            .subject()
            .iter_attributes()
            .find(|a| a.attr_type().to_id_string() == CALLSIGN_OID)
            .and_then(|a| a.as_str().ok())
            .filter(|c| valid_callsign(c))
            .ok_or("no callsign")?
            .to_string();
        let mut names = Vec::new();
        for ext in cert.extensions() {
            match ext.parsed_extension() {
                ParsedExtension::CertificatePolicies(list) => {
                    if list
                        .iter()
                        .any(|p| p.policy_id.to_id_string() == SWL_POLICY)
                    {
                        return Err("listener (SWL) certificate".into());
                    }
                }
                ParsedExtension::SubjectAlternativeName(san) => {
                    for name in &san.general_names {
                        match name {
                            GeneralName::DNSName(d) => names.push(d.to_string()),
                            GeneralName::IPAddress(b) => {
                                if let Ok(a) = <[u8; 4]>::try_from(*b) {
                                    names.push(std::net::Ipv4Addr::from(a).to_string());
                                } else if let Ok(a) = <[u8; 16]>::try_from(*b) {
                                    names.push(std::net::Ipv6Addr::from(a).to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        // The point's length gives the curve; anything but P-256 and P-384 is refused.
        let point: &[u8] = &cert.public_key().subject_public_key.data;
        let ecdsa = match (point.len(), EcdsaPublicKey::from_sec1_bytes(point)) {
            (65, Ok(k @ EcdsaPublicKey::NistP256(_)))
            | (97, Ok(k @ EcdsaPublicKey::NistP384(_))) => k,
            _ => return Err("key is not ECDSA P-256 or P-384".into()),
        };
        Ok(Cert {
            callsign,
            names,
            key: PublicKey::new(KeyData::Ecdsa(ecdsa), ""),
        })
    }
}

// [@ANCHOR: ham_clear_ssh_to_pem]
pub(crate) fn to_pem(der: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for chunk in der.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            b64.push(if i <= chunk.len() {
                T[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    let mut out = String::from("-----BEGIN CERTIFICATE-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push('\n');
    }
    out.push_str("-----END CERTIFICATE-----\n");
    out
}

pub(crate) fn self_signed(der: &[u8]) -> bool {
    X509Certificate::from_der(der).is_ok_and(|(_, c)| c.subject().as_raw() == c.issuer().as_raw())
}

/// hams.com Root A, a copy of the public certificate (the same file ham_clear_tls compiles in).
const HAMS_ROOT_A: &str = include_str!("../certs/root_a.pem");

// [@ANCHOR: ham_clear_ssh_trust]
/// The roots, intermediate CAs and revocation lists we hold. Everything is local; nothing is fetched.
#[derive(Clone, Default)]
pub struct Trust {
    roots: Vec<CertificateDer<'static>>,
    intermediates: Vec<CertificateDer<'static>>,
    crls: Vec<CertificateRevocationListDer<'static>>,
}

fn certs(pem: &str) -> Result<Vec<CertificateDer<'static>>, Error> {
    CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|e| Error::Setup(format!("CA bundle: {e:?}")))
}

impl Trust {
    /// Trusts hams.com: Root A, compiled in. CA certificates below it come from the peer and from our own file.
    pub fn hams() -> Result<Self, Error> {
        Self::from_bundle(HAMS_ROOT_A)
    }

    // [@ANCHOR: ham_clear_ssh_trust_from_bundle]
    /// From a CA bundle (PEM): its self-signed certificates become the roots, the others intermediates.
    pub fn from_bundle(bundle_pem: &str) -> Result<Self, Error> {
        let mut trust = Trust::default();
        trust.add_ca(bundle_pem)?;
        if trust.roots.is_empty() {
            return Err(Error::Setup(
                "the CA bundle holds no root certificate".into(),
            ));
        }
        Ok(trust)
    }

    // [@ANCHOR: ham_clear_ssh_trust_add_ca]
    /// Adds CA certificates (PEM): a self-signed one becomes a trusted root, any other an intermediate. Only give it files you
    /// got from hams.com or your own test CA.
    pub fn add_ca(&mut self, pem: &str) -> Result<(), Error> {
        for der in certs(pem)? {
            X509Certificate::from_der(&der).map_err(|e| Error::Setup(format!("CA bundle: {e}")))?;
            if self_signed(&der) {
                self.roots.push(der);
            } else {
                self.intermediates.push(der);
            }
        }
        Ok(())
    }

    // [@ANCHOR: ham_clear_ssh_trust_with_helpers]
    pub(crate) fn with_helpers(&self, helpers: &[CertificateDer<'static>]) -> Self {
        let mut trust = self.clone();
        trust
            .intermediates
            .extend(helpers.iter().filter(|c| !self_signed(c)).cloned());
        trust
    }

    // [@ANCHOR: ham_clear_ssh_trust_add_crls]
    /// Adds revocation lists (PEM, any number). Empty text means none: nothing is revoked (HAM-0007). Text that is present
    /// but unreadable is an error.
    pub fn add_crls(&mut self, pem: &str) -> Result<(), Error> {
        if pem.trim().is_empty() {
            return Ok(());
        }
        let list: Vec<CertificateRevocationListDer<'static>> =
            CertificateRevocationListDer::pem_slice_iter(pem.as_bytes())
                .collect::<Result<_, _>>()
                .map_err(|e| Error::Setup(format!("CRL: {e:?}")))?;
        if list.is_empty() {
            return Err(Error::Setup("CRL file holds no revocation list".into()));
        }
        for der in &list {
            OwnedCertRevocationList::from_der(der)
                .map_err(|e| Error::Setup(format!("CRL: {e:?}")))?;
        }
        self.crls.extend(list);
        Ok(())
    }

    // [@ANCHOR: ham_clear_ssh_trust_load]
    /// Loads a CA bundle file and, when given and present, a revocation list file.
    pub fn load(bundle: impl AsRef<Path>, crl: Option<&Path>) -> Result<Self, Error> {
        let mut trust = Self::from_bundle(&std::fs::read_to_string(bundle)?)?;
        if let Some(path) = crl {
            match std::fs::read_to_string(path) {
                Ok(text) => trust.add_crls(&text)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(trust)
    }

    // [@ANCHOR: ham_clear_ssh_verify]
    /// Checks a presented chain (PEM, the peer's certificate first) for `role` at the present time. The extra certificates
    /// only help to build the chain; no root ever comes from the peer. The caller still has to match the peer's handshake key
    /// to [`Peer::key`], and the name or callsign it expects.
    pub fn verify(&self, chain_pem: &str, role: Role) -> Result<Peer, Error> {
        let refused = |s: String| Error::Refused(s);
        let presented: Vec<CertificateDer<'static>> =
            CertificateDer::pem_slice_iter(chain_pem.as_bytes())
                .collect::<Result<_, _>>()
                .map_err(|e| refused(format!("unreadable certificate: {e:?}")))?;
        let (leaf, helpers) = presented
            .split_first()
            .ok_or_else(|| refused("no certificate presented".into()))?;
        let anchors = self
            .roots
            .iter()
            .map(|r| webpki::anchor_from_trusted_cert(r).map(|a| a.to_owned()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| Error::Setup(format!("root certificate: {e:?}")))?;
        let intermediates: Vec<CertificateDer<'_>> =
            self.intermediates.iter().chain(helpers).cloned().collect();
        let crls = self
            .crls
            .iter()
            .map(|d| OwnedCertRevocationList::from_der(d).map(CertRevocationList::from))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| Error::Setup(format!("CRL: {e:?}")))?;
        let crl_refs: Vec<&CertRevocationList<'_>> = crls.iter().collect();
        // A stale list still revokes what it lists, and no list for an issuer means not revoked (HAM-0007).
        let revocation = RevocationOptionsBuilder::new(&crl_refs).ok().map(|b| {
            b.with_status_policy(UnknownStatusPolicy::Allow)
                .with_expiration_policy(ExpirationPolicy::Ignore)
                .build()
        });
        let usage = match role {
            Role::Client => KeyUsage::client_auth(),
            Role::Server => KeyUsage::server_auth(),
        };
        let end = EndEntityCert::try_from(leaf).map_err(|e| refused(format!("{e:?}")))?;
        end.verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &anchors,
            &intermediates,
            UnixTime::now(),
            usage,
            revocation,
            None,
        )
        .map_err(|e| refused(format!("certificate chain: {e:?}")))?;
        let cert = Cert::parse(leaf).map_err(refused)?;
        Ok(Peer {
            callsign: cert.callsign,
            names: cert.names,
            key: cert.key,
        })
    }
}
