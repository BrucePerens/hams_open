// SPDX-License-Identifier: AGPL-3.0-or-later
use std::path::Path;

use pki_types::pem::PemObject;
use pki_types::CertificateDer;
use russh::keys::ssh_key::private::{EcdsaKeypair, KeypairData};
use russh::keys::ssh_key::public::EcdsaPublicKey;
use russh::keys::{Algorithm, PrivateKey};

use crate::trust::{self, Cert};
use crate::Error;

// [@ANCHOR: ham_clear_ssh_identity]
/// Our own certificate chain and private key.
#[derive(Clone)]
pub struct Identity {
    pub(crate) chain_pem: String,
    pub(crate) key: PrivateKey,
    /// The CA certificates from our own file, used as helpers when building a peer's chain (never as roots).
    pub(crate) authorities: Vec<CertificateDer<'static>>,
    callsign: String,
}

impl Identity {
    /// Loads `cert` (PEM: your certificate first, then any intermediate CA certificates) and `key` (PEM, ECDSA P-256 or P-384).
    /// `passphrase` is for an encrypted PKCS#8 or OpenSSH key.
    pub fn load(
        cert: impl AsRef<Path>,
        key: impl AsRef<Path>,
        passphrase: Option<&str>,
    ) -> Result<Self, Error> {
        Self::from_pem(
            &std::fs::read_to_string(cert)?,
            &std::fs::read_to_string(key)?,
            passphrase,
        )
    }

    /// From one PEM file holding the certificate chain and the unencrypted key: the file hams.com downloads.
    pub fn from_pem_file(path: impl AsRef<Path>) -> Result<Self, Error> {
        let pem = std::fs::read_to_string(path)?;
        Self::from_pem(&pem, &pem, None)
    }

    // [@ANCHOR: ham_clear_ssh_identity_from_pem]
    /// The same from PEM text held in memory.
    pub fn from_pem(
        cert_pem: &str,
        key_pem: &str,
        passphrase: Option<&str>,
    ) -> Result<Self, Error> {
        let chain: Vec<CertificateDer<'static>> =
            CertificateDer::pem_slice_iter(cert_pem.as_bytes())
                .collect::<Result<_, _>>()
                .map_err(|e| Error::Setup(format!("certificate file: {e:?}")))?;
        let leaf = chain
            .first()
            .ok_or_else(|| Error::Setup("certificate file holds no certificate".into()))?;
        // Parsing applies the rules of our own certificate too: callsign, not a listener, P-256 or P-384.
        let cert = Cert::parse(leaf).map_err(|e| Error::Setup(format!("our certificate: {e}")))?;
        let key = decode_key(key_pem, passphrase)?;
        if !matches!(key.algorithm(), Algorithm::Ecdsa { .. })
            || key.public_key().key_data() != cert.key.key_data()
        {
            return Err(Error::Setup(
                "the private key is not the key of the certificate".into(),
            ));
        }
        // Roots are not sent: the other end has its own, and they would only use up the size limit.
        let chain_pem = chain
            .iter()
            .enumerate()
            .filter(|(i, c)| *i == 0 || !trust::self_signed(c))
            .map(|(_, c)| trust::to_pem(c))
            .collect::<String>();
        if chain_pem.len() >= trust::MAX_CHAIN {
            return Err(Error::Setup(format!(
                "certificate chain is over {} bytes",
                trust::MAX_CHAIN
            )));
        }
        Ok(Identity {
            chain_pem,
            key,
            authorities: chain.into_iter().skip(1).collect(),
            callsign: cert.callsign,
        })
    }

    /// The callsign in our certificate.
    pub fn callsign(&self) -> &str {
        &self.callsign
    }
}

// [@ANCHOR: ham_clear_ssh_decode_key]
fn decode_key(pem: &str, passphrase: Option<&str>) -> Result<PrivateKey, Error> {
    // "EC PRIVATE KEY" (SEC1, what `openssl ecparam -genkey` writes) is not read by russh.
    if let Some(start) = pem.find("-----BEGIN EC PRIVATE KEY-----") {
        let block = &pem[start..];
        let data = if let Ok(k) = p256::SecretKey::from_sec1_pem(block) {
            let Ok(EcdsaPublicKey::NistP256(public)) =
                EcdsaPublicKey::from_sec1_bytes(&k.public_key().to_sec1_bytes())
            else {
                return Err(Error::Setup("unreadable EC private key".into()));
            };
            EcdsaKeypair::NistP256 {
                public,
                private: k.into(),
            }
        } else if let Ok(k) = p384::SecretKey::from_sec1_pem(block) {
            let Ok(EcdsaPublicKey::NistP384(public)) =
                EcdsaPublicKey::from_sec1_bytes(&k.public_key().to_sec1_bytes())
            else {
                return Err(Error::Setup("unreadable EC private key".into()));
            };
            EcdsaKeypair::NistP384 {
                public,
                private: k.into(),
            }
        } else {
            return Err(Error::Setup(
                "unreadable EC private key (only P-256 and P-384)".into(),
            ));
        };
        return PrivateKey::new(KeypairData::Ecdsa(data), "")
            .map_err(|e| Error::Setup(format!("private key: {e}")));
    }
    russh::keys::decode_secret_key(pem, passphrase)
        .map_err(|e| Error::Setup(format!("private key: {e}")))
}
