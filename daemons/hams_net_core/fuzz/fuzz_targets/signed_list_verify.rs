// SPDX-License-Identifier: AGPL-3.0-or-later
//! `verify_list` on the published JSON, `parse_utc` and `unhex` on arbitrary text: no panic. The signature check accepts every signature, so
//! the payload parsing behind it is reached; the payload is also fed through a correctly shaped wrapper.
#![no_main]
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hams_net_core::crypto::{BadKey, Crypto};
use hams_net_core::signed_list::{parse_utc, unhex, verify_list};
use libfuzzer_sys::fuzz_target;

// [@ANCHOR: hams_net_core_fuzz_list_accept_all]
struct AcceptAll;
impl Crypto for AcceptAll {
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
        None
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = verify_list(&AcceptAll, text, &[0; 32], 1_800_000_000);
        let _ = parse_utc(text);
        let _ = unhex(text);
    }
    let wrapped = format!(
        "{{\"payload\":\"{}\",\"signature\":\"AAAA\"}}",
        STANDARD.encode(data)
    );
    let _ = verify_list(&AcceptAll, &wrapped, &[0; 32], 1_800_000_000);
});
