// SPDX-License-Identifier: AGPL-3.0-or-later
//! `login::respond` on an arbitrary request target (path and query from a LAN client): no panic, and a login request always gets an answer
//! that is an HTTP response.
#![no_main]
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hams_net_core::crypto::{BadKey, Crypto};
use hams_net_core::login::{respond, Challenges, SessionOpener, SessionRefused, Verifier};
use libfuzzer_sys::fuzz_target;

// [@ANCHOR: hams_net_core_fuzz_login_crypto]
struct C;
impl Crypto for C {
    fn sha256(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn sha512(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn ed25519_verify(&self, _: &[u8], _: &[u8], _: &[u8]) -> Result<bool, BadKey> {
        Ok(true)
    }
    fn base64_encode(&self, d: &[u8]) -> String {
        STANDARD.encode(d)
    }
    fn base64_decode(&self, t: &str) -> Option<Vec<u8>> {
        STANDARD.decode(t).ok()
    }
    fn random16(&self) -> Option<[u8; 16]> {
        Some([3; 16])
    }
}
// [@ANCHOR: hams_net_core_fuzz_login_verifier]
struct V;
impl Verifier for V {
    fn verify(&self, _: &str, _: &str, _: &str, _: &str) -> Option<String> {
        Some("K6BP".into())
    }
}
// [@ANCHOR: hams_net_core_fuzz_login_sessions]
struct S;
impl SessionOpener for S {
    fn open(&self, _: &str, _: &str, _: &str, _: u64) -> Result<(String, String), SessionRefused> {
        Ok(("s".into(), "e".into()))
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let ch = Challenges::default();
    // Issue a real challenge so the query branch past `take` is reached with its nonce.
    let _ = respond(hams_net_core::login::PATH, "site.ham", &ch, &V, &S, &C, 100);
    if let Some(r) = respond(text, "site.ham", &ch, &V, &S, &C, 100) {
        assert!(r.starts_with(b"HTTP/1.1 "));
    }
    let with_path = format!("{}?{}", hams_net_core::login::PATH, text);
    if let Some(r) = respond(&with_path, "site.ham", &ch, &V, &S, &C, 100) {
        assert!(r.starts_with(b"HTTP/1.1 "));
    }
});
