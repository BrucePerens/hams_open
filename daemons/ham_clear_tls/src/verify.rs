// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Whether a peer's certificate chain is a hams.com (HAM-0008) chain that names a callsign. No network is used.

use crate::Error;
use rustls::pki_types::{pem::PemObject, CertificateDer, CertificateRevocationListDer, UnixTime};
use std::sync::Arc;
use webpki::{CertRevocationList, KeyUsage, OwnedCertRevocationList, RevocationOptionsBuilder};
use x509_parser::prelude::{FromDer, ParsedExtension, X509Certificate};

/// Root A of hams.com, the one trust anchor.
const HAMS_ROOT: &[u8] = include_bytes!("../certs/root_a.pem");

/// Subject attribute holding the callsign (HAM-0008 section 1).
const CALLSIGN_OID: &str = "1.3.6.1.4.1.66926.1.1";
/// Policy of a relay or station certificate (serverAuth).
const STATION_POLICY: &str = "1.3.6.1.4.1.66926.2.1";
/// Policy of a licensed member certificate (clientAuth).
const LICENSED_POLICY: &str = "1.3.6.1.4.1.66926.2.2";
/// Policy of a listener (SWL) certificate, never accepted.
const LISTENER_POLICY: &str = "1.3.6.1.4.1.66926.2.3";

// [@ANCHOR: ham_clear_tls_struct_trust]
/// Whom to believe: a root certificate, and the revocation lists held.
#[derive(Debug, Clone)]
pub struct Trust {
    root: CertificateDer<'static>,
    crls: Vec<Arc<CertRevocationList<'static>>>,
}

impl Trust {
    // [@ANCHOR: ham_clear_tls_trust]
    /// Trust the hams.com root that is compiled into this library.
    pub fn hams() -> Result<Self, Error> {
        Self::with_root_pem(HAMS_ROOT)
    }

    /// Trust another root instead (tests, or another issuer that follows HAM-0008).
    pub fn with_root_pem(pem: &[u8]) -> Result<Self, Error> {
        let root = CertificateDer::from_pem_slice(pem)
            .map_err(|e| Error::Config(format!("root certificate: {e:?}")))?;
        Ok(Trust {
            root,
            crls: Vec::new(),
        })
    }

    // [@ANCHOR: ham_clear_tls_add_crl]
    /// Add a certificate revocation list, PEM or DER. A list past its date is still used; a certificate that no held list names is
    /// accepted (HAM-0008 section 8).
    pub fn add_crl(&mut self, data: &[u8]) -> Result<(), Error> {
        let der = if data.starts_with(b"-----") {
            CertificateRevocationListDer::from_pem_slice(data)
                .map_err(|e| Error::Config(format!("CRL: {e:?}")))?
        } else {
            CertificateRevocationListDer::from(data.to_vec())
        };
        let crl = OwnedCertRevocationList::from_der(&der)
            .map_err(|e| Error::Config(format!("CRL: {e:?}")))?;
        self.crls.push(Arc::new(crl.into()));
        Ok(())
    }

    // [@ANCHOR: ham_clear_tls_verify_peer]
    /// The callsign of `leaf`, if it chains to the root through `intermediates`, is valid at `now`, is not revoked, and is a licensed
    /// member or station certificate with exactly one well-formed callsign. The error says why not.
    pub fn verify(
        &self,
        leaf: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<String, String> {
        let (callsign, usage) = read_leaf(leaf)?;
        let ee = webpki::EndEntityCert::try_from(leaf)
            .map_err(|e| format!("unreadable certificate: {e:?}"))?;
        let anchor = webpki::anchor_from_trusted_cert(&self.root)
            .map_err(|e| format!("unusable root: {e:?}"))?;
        let crls: Vec<&CertRevocationList<'_>> = self.crls.iter().map(Arc::as_ref).collect();
        let revocation = match RevocationOptionsBuilder::new(&crls) {
            Ok(b) => Some(
                b.with_status_policy(webpki::UnknownStatusPolicy::Allow)
                    .build(),
            ),
            Err(_) => None, // no list held
        };
        ee.verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            intermediates,
            now,
            usage,
            revocation,
            None,
        )
        .map_err(|e| format!("certificate of {callsign} refused: {e:?}"))?;
        Ok(callsign)
    }
}

/// Capital letters and digits, at least one of each, up to three parts joined by `/`, each 1 to 8 characters.
fn callsign_shaped(c: &str) -> bool {
    let parts: Vec<&str> = c.split('/').collect();
    parts.len() <= 3
        && parts.iter().all(|p| {
            (1..=8).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
        && c.bytes().any(|b| b.is_ascii_digit())
        && c.bytes().any(|b| b.is_ascii_uppercase())
}

// [@ANCHOR: ham_clear_tls_read_leaf]
/// The callsign and the key usage the chain must allow, from the certificate's policy and subject.
fn read_leaf(leaf: &[u8]) -> Result<(String, KeyUsage), String> {
    let (_, cert) =
        X509Certificate::from_der(leaf).map_err(|_| "unreadable certificate".to_string())?;
    let mut policies = Vec::new();
    for ext in cert.extensions() {
        if let ParsedExtension::CertificatePolicies(list) = ext.parsed_extension() {
            policies.extend(list.iter().map(|p| p.policy_id.to_id_string()));
        }
    }
    let has = |want: &str| policies.iter().any(|p| p == want);
    let usage = if has(LISTENER_POLICY) {
        return Err("listener certificate (no transmit licence)".into());
    } else if has(LICENSED_POLICY) {
        KeyUsage::client_auth()
    } else if has(STATION_POLICY) {
        KeyUsage::server_auth()
    } else {
        return Err("not a licensed member or station certificate".into());
    };
    let found: Vec<String> = cert
        .subject()
        .iter_attributes()
        .filter(|a| a.attr_type().to_id_string() == CALLSIGN_OID)
        .map(|a| a.as_str().unwrap_or("").to_ascii_uppercase())
        .collect();
    match found.as_slice() {
        [c] if callsign_shaped(c) => Ok((c.clone(), usage)),
        [] => Err("no callsign".into()),
        _ => Err("malformed or conflicting callsign".into()),
    }
}
