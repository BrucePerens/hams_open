#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A signed document must move the sequence forward; one that does not is a replay, not a change.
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
#[test]
fn a_delta_that_does_not_advance_the_sequence_is_refused_and_never_grows_the_chain() {
    let c = Sig(Fake::default());
    let mut l = list(&c);
    let ap = |l: &mut DeprecationList, j: &str| {
        let (b, s) = signed(j);
        l.apply(&c, &b, &s)
    };
    assert!(ap(&mut l, &full(2)).is_some());
    for _ in 0..1000 {
        assert!(
            ap(&mut l, &delta(2, 2)).is_none(),
            "a delta from 2 to 2 applied"
        );
    }
    assert!(ap(&mut l, &delta(2, 1)).is_none());
    assert_eq!(l.seq(), 2);
    // Nothing was chained: a neighbour at 1 is sent the full list alone (one line).
    assert_eq!(l.gossip_reply("HAMS-GOSSIP 1").lines().count(), 1);
}

// Tests [@ANCHOR: hams_net_core_deprecation_take_log]
#[test]
fn a_full_list_with_a_lower_seq_is_refused_logged_and_the_held_list_kept() {
    let c = Sig(Fake::default());
    let mut l = list(&c);
    let (b, s) = signed(&full(5));
    assert!(l.apply(&c, &b, &s).is_some());
    assert!(l.take_log().is_empty());
    let (b, s) = signed(&full(3));
    assert!(l.apply(&c, &b, &s).is_none());
    assert_eq!(l.seq(), 5);
    let log = l.take_log();
    assert_eq!(log.len(), 1);
    assert!(
        log[0].contains("seq 3 lower than the held seq 5"),
        "{log:?}"
    );
    assert!(l.take_log().is_empty());
}

// Tests [@ANCHOR: hams_net_core_deprecation_take_log]
#[test]
fn refused_lower_full_lists_never_grow_the_log_without_bound() {
    let c = Sig(Fake::default());
    let mut l = list(&c);
    let (b, s) = signed(&full(5));
    assert!(l.apply(&c, &b, &s).is_some());
    let (b, s) = signed(&full(3));
    for _ in 0..1000 {
        assert!(l.apply(&c, &b, &s).is_none());
    }
    assert!(l.take_log().len() <= 64);
}
