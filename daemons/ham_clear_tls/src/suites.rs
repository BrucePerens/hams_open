// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! The two RFC 9150 cipher suites for rustls. Nothing in this module encrypts: a record is sent as it is, followed by an HMAC.
//!
//! RFC 9150 needs a write key and a write IV as long as the hash (32 or 48 bytes). rustls 0.23 only hands a suite a key of at most 32
//! bytes and an IV of 12, so this module does not use what rustls derives. Instead the HKDF given to rustls notices the one request for
//! a record "key", answers it with a 32-byte handle, and remembers the traffic secret under that handle; the suite then derives the real
//! key and IV from the secret itself, with the same TLS 1.3 HKDF-Expand-Label. rustls is used unmodified.

use ring::hmac;
use rustls::crypto::cipher::{
    make_tls13_aad, AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, MessageDecrypter,
    MessageEncrypter, OutboundOpaqueMessage, OutboundPlainMessage, PrefixedPayload,
    Tls13AeadAlgorithm, UnsupportedOperationError,
};
use rustls::crypto::tls13::{Hkdf, HkdfExpander, OkmBlock, OutputLengthError};
use rustls::crypto::{hash, ActiveKeyExchange};
use rustls::{
    CipherSuite, CipherSuiteCommon, ConnectionTrafficSecrets, ContentType, Error, ProtocolVersion,
};
use rustls::{SupportedCipherSuite, Tls13CipherSuite};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

/// Length of the handle given to rustls in place of a key.
const HANDLE: usize = 32;
/// The HKDF label rustls sends when it derives a record key: length 32, "tls13 key", empty context.
const KEY_INFO: &[u8] = b"\x00\x20\x09tls13 key\x00";

// [@ANCHOR: ham_clear_tls_secrets]
/// Handle to (secret, pickups due).
type Secrets = HashMap<[u8; HANDLE], (Vec<u8>, usize)>;

/// Traffic secrets waiting to be picked up, by handle, with the number of pickups due (a client and a server in one process derive the
/// same secret).
static SECRETS: LazyLock<Mutex<Secrets>> = LazyLock::new(Mutex::default);

// [@ANCHOR: ham_clear_tls_handle]
/// Store `secret` and return the handle that stands for it.
fn store(alg: hmac::Algorithm, secret: &[u8]) -> [u8; HANDLE] {
    let tag = hmac::sign(&hmac::Key::new(alg, secret), b"ham_clear_tls handle");
    let mut handle = [0; HANDLE];
    handle.copy_from_slice(&tag.as_ref()[..HANDLE]);
    let mut map = SECRETS.lock().unwrap_or_else(PoisonError::into_inner);
    map.entry(handle).or_insert_with(|| (secret.to_vec(), 0)).1 += 1;
    handle
}

/// Pick up the secret behind a handle.
// [@ANCHOR: ham_clear_tls_take]
fn take(handle: &[u8]) -> Option<Vec<u8>> {
    let handle: [u8; HANDLE] = handle.try_into().ok()?;
    let mut map = SECRETS.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = map.get_mut(&handle)?;
    entry.1 -= 1;
    if entry.1 == 0 {
        map.remove(&handle).map(|e| e.0)
    } else {
        Some(entry.0.clone())
    }
}

// [@ANCHOR: ham_clear_tls_expand_label]
/// HKDF-Expand-Label(secret, label, "", hash length) of RFC 8446 section 7.1: for that length HKDF-Expand is one HMAC.
fn expand_label(alg: hmac::Algorithm, secret: &[u8], label: &str) -> Vec<u8> {
    let len = alg.digest_algorithm().output_len();
    let mut info = vec![0, len as u8, 6 + label.len() as u8];
    info.extend_from_slice(b"tls13 ");
    info.extend_from_slice(label.as_bytes());
    info.extend_from_slice(&[0, 1]); // empty context, then the HKDF block counter
    hmac::sign(&hmac::Key::new(alg, secret), &info)
        .as_ref()
        .to_vec()
}

// [@ANCHOR: ham_clear_tls_protector]
/// One direction of a connection.
struct Protector {
    key: hmac::Key,
    iv: Vec<u8>,
}

impl Protector {
    fn new(alg: hmac::Algorithm, handle: &[u8]) -> Option<Self> {
        let secret = take(handle)?;
        Some(Protector {
            key: hmac::Key::new(alg, &expand_label(alg, &secret, "key")),
            iv: expand_label(alg, &secret, "iv"),
        })
    }

    fn tag_len(&self) -> usize {
        self.iv.len()
    }

    // [@ANCHOR: ham_clear_tls_record_mac]
    /// The data the record HMAC covers (RFC 9150 section 5): nonce, record header, inner plaintext.
    fn covered(&self, seq: u64, inner: &[u8]) -> Vec<u8> {
        let mut nonce = self.iv.clone();
        let offset = nonce.len() - 8;
        for (n, s) in nonce[offset..].iter_mut().zip(seq.to_be_bytes()) {
            *n ^= s;
        }
        nonce.extend_from_slice(&make_tls13_aad(inner.len() + self.tag_len()));
        nonce.extend_from_slice(inner);
        nonce
    }
}

// [@ANCHOR: ham_clear_tls_layer]
/// The record layer for one direction; `None` if rustls did not derive its key the expected way (every record then fails).
struct Layer(Option<Protector>);

impl MessageEncrypter for Layer {
    // [@ANCHOR: ham_clear_tls_record_write]
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let p = self.0.as_ref().ok_or(Error::EncryptError)?;
        let mut inner = Vec::with_capacity(msg.payload.len() + 1);
        msg.payload.copy_to_vec(&mut inner);
        inner.push(u8::from(msg.typ));
        let tag = hmac::sign(&p.key, &p.covered(seq, &inner));
        let mut out = PrefixedPayload::with_capacity(inner.len() + p.tag_len());
        out.extend_from_slice(&inner);
        out.extend_from_slice(tag.as_ref());
        Ok(OutboundOpaqueMessage::new(
            ContentType::ApplicationData,
            ProtocolVersion::TLSv1_2,
            out,
        ))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + 1 + self.0.as_ref().map_or(0, Protector::tag_len)
    }
}

impl MessageDecrypter for Layer {
    // [@ANCHOR: ham_clear_tls_record_read]
    fn decrypt<'a>(
        &mut self,
        mut msg: InboundOpaqueMessage<'a>,
        seq: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let p = self.0.as_ref().ok_or(Error::DecryptError)?;
        let body: &[u8] = &msg.payload;
        let len = body
            .len()
            .checked_sub(p.tag_len())
            .ok_or(Error::DecryptError)?;
        let (inner, tag) = body.split_at(len);
        hmac::verify(&p.key, &p.covered(seq, inner), tag).map_err(|_| Error::DecryptError)?;
        msg.payload.truncate(len);
        msg.into_tls13_unpadded_message()
    }
}

// [@ANCHOR: ham_clear_tls_integrity]
/// The suite's "AEAD": HMAC only.
struct Integrity(hmac::Algorithm);

impl Tls13AeadAlgorithm for Integrity {
    fn encrypter(&self, key: AeadKey, _: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Layer(Protector::new(self.0, key.as_ref())))
    }

    fn decrypter(&self, key: AeadKey, _: Iv) -> Box<dyn MessageDecrypter> {
        Box::new(Layer(Protector::new(self.0, key.as_ref())))
    }

    fn key_len(&self) -> usize {
        HANDLE
    }

    fn extract_keys(
        &self,
        _: AeadKey,
        _: Iv,
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}

// [@ANCHOR: ham_clear_tls_handle_hkdf]
/// rustls' own HKDF, plus the handle substitution for record keys.
struct HandleHkdf {
    inner: &'static dyn Hkdf,
    alg: hmac::Algorithm,
}

// [@ANCHOR: ham_clear_tls_expander]
struct Expander {
    inner: Box<dyn HkdfExpander>,
    alg: hmac::Algorithm,
    secret: Vec<u8>,
}

impl HkdfExpander for Expander {
    // [@ANCHOR: ham_clear_tls_expand]
    fn expand_slice(&self, info: &[&[u8]], output: &mut [u8]) -> Result<(), OutputLengthError> {
        if output.len() == HANDLE && info.concat() == KEY_INFO {
            output.copy_from_slice(&store(self.alg, &self.secret));
            return Ok(());
        }
        self.inner.expand_slice(info, output)
    }

    fn expand_block(&self, info: &[&[u8]]) -> OkmBlock {
        self.inner.expand_block(info)
    }

    fn hash_len(&self) -> usize {
        self.inner.hash_len()
    }
}

impl Hkdf for HandleHkdf {
    fn extract_from_zero_ikm(&self, salt: Option<&[u8]>) -> Box<dyn HkdfExpander> {
        self.inner.extract_from_zero_ikm(salt)
    }

    fn extract_from_secret(&self, salt: Option<&[u8]>, secret: &[u8]) -> Box<dyn HkdfExpander> {
        self.inner.extract_from_secret(salt, secret)
    }

    fn expander_for_okm(&self, okm: &OkmBlock) -> Box<dyn HkdfExpander> {
        Box::new(Expander {
            inner: self.inner.expander_for_okm(okm),
            alg: self.alg,
            secret: okm.as_ref().to_vec(),
        })
    }

    fn hmac_sign(&self, key: &OkmBlock, message: &[u8]) -> rustls::crypto::hmac::Tag {
        self.inner.hmac_sign(key, message)
    }

    fn extract_from_kx_shared_secret(
        &self,
        salt: Option<&[u8]>,
        kx: Box<dyn ActiveKeyExchange>,
        peer_pub_key: &[u8],
    ) -> Result<Box<dyn HkdfExpander>, Error> {
        self.inner
            .extract_from_kx_shared_secret(salt, kx, peer_pub_key)
    }
}

/// Build one suite from the hash and HKDF of the rustls ring suite of the same hash.
// [@ANCHOR: ham_clear_tls_build_suite]
fn build(
    id: u16,
    base: SupportedCipherSuite,
    alg: hmac::Algorithm,
    aead: &'static Integrity,
) -> Option<SupportedCipherSuite> {
    #[allow(irrefutable_let_patterns)]
    // rustls has a second variant only when its tls12 feature is on
    let SupportedCipherSuite::Tls13(base) = base
    else {
        return None;
    };
    let hash_provider: &'static dyn hash::Hash = base.common.hash_provider;
    let hkdf_provider = Box::leak(Box::new(HandleHkdf {
        inner: base.hkdf_provider,
        alg,
    }));
    Some(SupportedCipherSuite::Tls13(Box::leak(Box::new(
        Tls13CipherSuite {
            common: CipherSuiteCommon {
                suite: CipherSuite::from(id),
                hash_provider,
                confidentiality_limit: u64::MAX,
            },
            hkdf_provider,
            aead_alg: aead,
            quic: None,
        },
    ))))
}

// [@ANCHOR: ham_clear_tls_suites]
/// `TLS_SHA256_SHA256` (0xC0B4) and `TLS_SHA384_SHA384` (0xC0B5), built once.
pub(crate) fn suites() -> Vec<SupportedCipherSuite> {
    static SHA256: Integrity = Integrity(hmac::HMAC_SHA256);
    static SHA384: Integrity = Integrity(hmac::HMAC_SHA384);
    static SUITES: LazyLock<Vec<SupportedCipherSuite>> = LazyLock::new(|| {
        use rustls::crypto::ring::cipher_suite::{
            TLS13_AES_128_GCM_SHA256, TLS13_AES_256_GCM_SHA384,
        };
        [
            build(0xC0B4, TLS13_AES_128_GCM_SHA256, hmac::HMAC_SHA256, &SHA256),
            build(0xC0B5, TLS13_AES_256_GCM_SHA384, hmac::HMAC_SHA384, &SHA384),
        ]
        .into_iter()
        .flatten()
        .collect()
    });
    SUITES.clone()
}
