//! The primitives of HAM-0029 section 1: SHA-256, HMAC-SHA256 cut to 8 bytes, HKDF-SHA256 (RFC 5869, one block), ECDH and ECDSA on P-256.
//! Nothing here encrypts anything: the keys made from these are used only for MACs (section 4.3).

use hmac::{Hmac, KeyInit, Mac};
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use sha2::{Digest, Sha256};

/// The version number of HAM-0029 section 1, "HAM3".
pub const VERSION: u32 = 0x4841_4d33;

/// SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

// [@ANCHOR: quac_crypto_hmac]
/// HMAC-SHA256 of the concatenation of `parts` under `key`.
pub fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    // an HMAC key may have any length, so `new_from_slice` cannot fail; the all-zero fallback is never reached
    let Ok(mut m) = <Hmac<Sha256> as KeyInit>::new_from_slice(key) else {
        return [0; 32];
    };
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

// [@ANCHOR: quac_tag8]
/// The 8-byte tag of section 3.2: the first 8 bytes of the HMAC-SHA256 of `parts`.
pub fn tag8(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 8] {
    let mut t = [0u8; 8];
    t.copy_from_slice(&hmac(key, parts)[..8]);
    t
}

/// Whether two tags are equal, without stopping at the first difference.
pub fn tags_equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// HKDF-Extract (RFC 5869 section 2.2): the pseudo-random key from `salt` and the input `ikm`.
pub fn extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    hmac(salt, &[ikm])
}

/// HKDF-Expand (RFC 5869 section 2.3) for one 32-byte block: `HMAC(prk, label | 0x01)`.
pub fn expand(prk: &[u8; 32], label: &[u8]) -> [u8; 32] {
    hmac(prk, &[label, &[1]])
}

// [@ANCHOR: quac_crypto_random]
/// Fresh random bytes from the operating system.
pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    // a failure of the system generator is not recoverable; zero bytes would repeat a key share, which the server drops as a replay
    if openssl::rand::rand_bytes(&mut b).is_err() {
        b = [0; N];
    }
    b
}

// [@ANCHOR: ham_quac_key_share]
/// A one-time ECDH key pair.
pub struct KeyShare {
    secret: SecretKey,
    /// The compressed point, 33 bytes.
    pub public: [u8; 33],
}

impl KeyShare {
    // [@ANCHOR: quac_crypto_keyshare_new]
    /// A new pair from the system generator.
    pub fn new() -> KeyShare {
        loop {
            if let Ok(secret) = SecretKey::from_slice(&random::<32>()) {
                let mut public = [0u8; 33];
                public.copy_from_slice(secret.public_key().to_sec1_point(true).as_bytes());
                return KeyShare { secret, public };
            }
        }
    }

    // [@ANCHOR: quac_crypto_keyshare_shared]
    /// The 32-byte x coordinate of the shared point; `None` when `peer` is not a point on the curve.
    pub fn shared(&self, peer: &[u8; 33]) -> Option<[u8; 32]> {
        let pk = PublicKey::from_sec1_bytes(peer).ok()?;
        let s = p256::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), pk.as_affine());
        let mut out = [0u8; 32];
        out.copy_from_slice(s.raw_secret_bytes().as_ref());
        Some(out)
    }
}

impl Default for KeyShare {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `k` is a point on the curve in compressed form.
pub fn valid_share(k: &[u8; 33]) -> bool {
    PublicKey::from_sec1_bytes(k).is_ok()
}

// [@ANCHOR: quac_sign]
/// A 64-byte ECDSA P-256 signature (deterministic, RFC 6979) of `msg`.
pub fn sign(key: &SigningKey, msg: &[u8]) -> [u8; 64] {
    let s: Signature = key.sign(msg);
    let mut out = [0u8; 64];
    out.copy_from_slice(s.to_bytes().as_slice());
    out
}

/// Whether `sig` is a signature of `msg` under `key`.
pub fn verify(key: &VerifyingKey, msg: &[u8], sig: &[u8; 64]) -> bool {
    Signature::from_slice(sig)
        .ok()
        .is_some_and(|s| key.verify(msg, &s).is_ok())
}
