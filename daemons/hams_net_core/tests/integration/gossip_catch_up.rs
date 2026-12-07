#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A neighbour that is far behind catches up from a long chain over repeated requests.
use crate::common;
use common::Fake;
use hams_net_core::crypto::{BadKey, Crypto};
use hams_net_core::deprecation::DeprecationList;
use std::hash::{DefaultHasher, Hash, Hasher};

struct Sig(Fake);
fn fake_sig(msg: &[u8]) -> Vec<u8> {
    let mut h = DefaultHasher::new();
    msg.hash(&mut h);
    h.finish().to_le_bytes().repeat(8)
}
impl Crypto for Sig {
    fn sha256(&self, d: &[u8]) -> Option<Vec<u8>> {
        self.0.sha256(d)
    }
    fn sha512(&self, d: &[u8]) -> Option<Vec<u8>> {
        self.0.sha512(d)
    }
    fn ed25519_verify(&self, key: &[u8], sig: &[u8], msg: &[u8]) -> Result<bool, BadKey> {
        if key.len() != 32 {
            return Err(BadKey);
        }
        Ok(sig == fake_sig(msg))
    }
    fn base64_encode(&self, d: &[u8]) -> String {
        self.0.base64_encode(d)
    }
    fn base64_decode(&self, t: &str) -> Option<Vec<u8>> {
        self.0.base64_decode(t)
    }
    fn random16(&self) -> Option<[u8; 16]> {
        self.0.random16()
    }
}
fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}
fn signed(json: &str) -> (String, String) {
    let mut sig = [b"Ed".as_slice(), &[9; 8]].concat();
    sig.extend_from_slice(&fake_sig(json.as_bytes()));
    (hex(json.as_bytes()), hex(&sig))
}
fn list(c: &Sig) -> DeprecationList {
    DeprecationList::new(c, &hex(&[b"Ed".as_slice(), &[9; 8], &[7; 32]].concat())).unwrap()
}
fn full(seq: u64) -> String {
    format!(r#"{{"entries":[{{"key":"K{seq}"}}],"kind":"full","seq":{seq}}}"#)
}
fn delta(from: u64, seq: u64) -> String {
    format!(
        r#"{{"add":[{{"key":"K{seq}"}}],"from":{from},"kind":"delta","remove":["K{from}"],"seq":{seq}}}"#
    )
}

// Tests [@ANCHOR: hams_net_core_deprecation_gossip_reply]
// Tests [@ANCHOR: hams_net_core_deprecation_accept_gossip]
#[test]
fn a_neighbour_behind_by_more_than_one_reply_still_catches_up() {
    let c = Sig(Fake::default());
    let (mut src, mut dst) = (list(&c), list(&c));
    let ap = |l: &mut DeprecationList, j: &str| {
        let (b, s) = signed(j);
        l.apply(&c, &b, &s)
    };
    ap(&mut src, &full(1));
    for n in 1..150 {
        ap(&mut src, &delta(n, n + 1));
    }
    for _ in 0..10 {
        let reply = src.gossip_reply(&dst.gossip_request());
        dst.accept_gossip(&c, &reply);
    }
    assert_eq!(dst.seq(), src.seq());
}
