#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A gossip reply stays within 60 lines while the signed chain is kept whole.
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

// Tests [@ANCHOR: hams_net_core_deprecation_apply]
// Tests [@ANCHOR: hams_net_core_deprecation_gossip_reply]
#[test]
fn a_reply_never_holds_more_than_sixty_lines_and_the_chain_stays_whole() {
    let c = Sig(Fake::default());
    let (mut l, mut fresh) = (list(&c), list(&c));
    let ap = |l: &mut DeprecationList, j: &str| {
        let (b, s) = signed(j);
        l.apply(&c, &b, &s)
    };
    assert!(ap(&mut l, &full(1)).is_some());
    for n in 1..500 {
        assert!(ap(&mut l, &delta(n, n + 1)).is_some());
        assert!(l.gossip_reply("HAMS-GOSSIP 0").lines().count() <= 60, "{n}");
    }
    // the reply starts with the full list, so a node at 0 can apply it
    let reply = l.gossip_reply("HAMS-GOSSIP 0");
    assert_eq!(reply.lines().count(), 60);
    assert!(reply.lines().next().unwrap().starts_with("full 0 "));
    // and repeated requests bring it to the end
    for _ in 0..10 {
        let reply = l.gossip_reply(&fresh.gossip_request());
        fresh.accept_gossip(&c, &reply);
    }
    assert_eq!(fresh.seq(), 500);
    // a full list starts a new chain
    assert!(ap(&mut l, &full(900)).is_some());
    assert_eq!(l.gossip_reply("HAMS-GOSSIP 0").lines().count(), 1);
}

// Tests [@ANCHOR: hams_net_core_deprecation_gossip_reply]
#[test]
fn a_reply_fits_one_udp_datagram_and_long_documents_continue_over_repeated_requests() {
    let c = Sig(Fake::default());
    let (mut l, mut fresh) = (list(&c), list(&c));
    let pad = "p".repeat(2000);
    let ap = |l: &mut DeprecationList, j: &str| {
        let (b, s) = signed(j);
        l.apply(&c, &b, &s)
    };
    assert!(ap(&mut l, &full(1)).is_some());
    for n in 1..50 {
        let j = format!(
            r#"{{"add":[{{"key":"K{}","reason":"{pad}"}}],"from":{n},"kind":"delta","remove":["K{n}"],"seq":{}}}"#,
            n + 1,
            n + 1
        );
        assert!(ap(&mut l, &j).is_some());
    }
    let reply = l.gossip_reply("HAMS-GOSSIP 0");
    assert!(reply.len() <= 60_000, "{}", reply.len());
    assert!(reply.lines().count() < 50, "cut at a whole line");
    for _ in 0..10 {
        let reply = l.gossip_reply(&fresh.gossip_request());
        fresh.accept_gossip(&c, &reply);
    }
    assert_eq!(fresh.seq(), 50);
}
