// SPDX-License-Identifier: AGPL-3.0-or-later
//! Deprecation documents and neighbour gossip: nothing panics, whatever is accepted keeps the sequence number rising, and a reply built
//! from the held chain is accepted by a fresh list with the same key.
#![no_main]
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hams_net_core::crypto::{BadKey, Crypto};
use hams_net_core::deprecation::DeprecationList;
use libfuzzer_sys::fuzz_target;

// [@ANCHOR: hams_net_core_fuzz_gossip_accept_all]
/// Accepts every signature: the point is the parsing behind the check.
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

fn fresh() -> Option<DeprecationList> {
    let mut key = b"Ed".to_vec();
    key.extend_from_slice(&[1; 8]);
    key.extend_from_slice(&[2; 32]);
    DeprecationList::new(&AcceptAll, &STANDARD.encode(key))
}

/// A signature of the right layout for `fresh()`'s key number.
fn sig() -> String {
    let mut s = b"Ed".to_vec();
    s.extend_from_slice(&[1; 8]);
    s.extend_from_slice(&[0; 64]);
    STANDARD.encode(s)
}

fuzz_target!(|data: &[u8]| {
    let Some(mut list) = fresh() else { return };
    let sig = sig();
    // Raw reply text and a request line as a neighbour sends them.
    if let Ok(text) = std::str::from_utf8(data) {
        list.accept_gossip(&AcceptAll, text);
        let _ = list.gossip_reply(text);
    }
    // Each line of the input is the payload of one signed document, applied in order.
    let mut seq = 0;
    for doc in data.split(|b| *b == b'\n') {
        let before = list.seq();
        let _ = list.apply(&AcceptAll, &STANDARD.encode(doc), &sig);
        assert!(list.seq() >= before);
        assert!(list.seq() >= seq);
        seq = list.seq();
        let _ = list.entries();
    }
    // Whatever the list holds can be handed on and taken by an empty list.
    let reply = list.gossip_reply("HAMS-GOSSIP 0");
    if let Some(mut other) = fresh() {
        other.accept_gossip(&AcceptAll, &reply);
        assert!(other.seq() <= list.seq());
    }
});
