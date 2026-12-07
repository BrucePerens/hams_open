#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Property tests for every parser of untrusted input in the core: random, truncated and bit-flipped bytes must never panic
//! and never allocate more than the input justifies.
use crate::common;
use common::Fake;
use hams_net_core::dane::{parse_tlsa, tlsa_query};
use hams_net_core::deprecation::DeprecationList;
use hams_net_core::directory::{parse_hubs, parse_lookup, Prefix60};
use hams_net_core::login::{respond, Challenges, SessionOpener, SessionRefused, Verifier};
use hams_net_core::policy::{format_utc, log_line, Whitelist};
use hams_net_core::signed_list::{parse_utc, unhex, verify_list};
use hams_net_core::siit::Block;
use proptest::prelude::*;

/// `data` cut at `cut` and with one bit flipped (both taken modulo the length).
fn mangle(data: &[u8], cut: usize, flip: usize) -> Vec<u8> {
    let mut v = data[..cut % (data.len() + 1)].to_vec();
    if !v.is_empty() {
        let i = flip % (v.len() * 8);
        v[i / 8] ^= 1 << (i % 8);
    }
    v
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

const LOOKUP: &str = r#"{"result":{"status":"success","callsign":"W1AW","prefix60":"2001:db8:0:10::/60","public_key":"abc=","endpoint":"[2001:db8::1]:51820","interest":["W1","7"]}}"#;
const HUBS: &str = r#"{"status":"success","hubs":[{"callsign":"K1","prefix60":"2001:db8:0:20::/60","public_key":"k","endpoint":"h:1"}]}"#;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn prefix_and_block_parse_anything(s in any::<String>(), t in "[0-9a-f:./]{0,48}") {
        for x in [&s, &t] {
            let _ = Prefix60::parse(x);
            let _ = Block::parse(x);
        }
        if let Ok(p) = Prefix60::parse(&t) {
            prop_assert_eq!(Prefix60::parse(&p.to_string()), Ok(p));
        }
    }

    #[test]
    fn directory_answers(s in any::<String>(), cut in any::<usize>(), flip in any::<usize>()) {
        let _ = parse_lookup(&s);
        let _ = parse_hubs(&s);
        for good in [LOOKUP, HUBS] {
            let m = text(&mangle(good.as_bytes(), cut, flip));
            let _ = parse_lookup(&m);
            let _ = parse_hubs(&m);
        }
    }

    #[test]
    fn whitelist_and_log(
        file in any::<String>(), host in any::<String>(), path in any::<String>(), secs in any::<u64>()
    ) {
        let mut w = Whitelist::parse(&file);
        w.add_site(&host, vec![path.clone()]);
        let _ = w.permits(&host);
        let _ = w.permits_path(&host, &path);
        let _ = w.permits_path(&host, &format!("/{path}/../x"));
        let line = format_utc(secs);
        prop_assert!(line.len() >= 20);
        let _ = log_line(secs, &host, &path, &file);
    }

    #[test]
    fn utc_text(s in any::<String>(), shaped in "[0-9+]{4}-[0-9+]{2}-[0-9+]{2}T[0-9+]{2}:[0-9+]{2}:[0-9+]{2}Z") {
        let _ = parse_utc(&s);
        let _ = parse_utc(&shaped);
    }

    #[test]
    fn utc_roundtrip(secs in 0u64..253_402_300_800) {
        prop_assert_eq!(parse_utc(&format_utc(secs)), Some(secs));
    }

    #[test]
    fn hex_text(s in any::<String>(), h in "[0-9a-fA-F]{0,64}") {
        let _ = unhex(&s);
        if h.len() % 2 == 0 {
            prop_assert_eq!(unhex(&h).map(|v| v.len()), Some(h.len() / 2));
        }
    }

    #[test]
    fn dns_answers(p in proptest::collection::vec(any::<u8>(), 0..600), cut in any::<usize>(), flip in any::<usize>()) {
        let recs = parse_tlsa(&p);
        // a record's data is copied from the packet, so nothing can exceed it
        prop_assert!(recs.iter().map(|r| r.3.len()).sum::<usize>() <= p.len());
        let mut good = tlsa_query("example.org", 443, 7).unwrap();
        good[2] |= 0x80;
        good[6..8].copy_from_slice(&[0, 3]);
        let _ = parse_tlsa(&mangle(&good, cut, flip));
        // lying counts and lengths
        let mut lie = p.clone();
        lie.resize(lie.len().max(12), 0);
        lie[3] &= 0xF0;
        lie[4..8].copy_from_slice(&[0xFF; 4]);
        prop_assert!(parse_tlsa(&lie).iter().map(|r| r.3.len()).sum::<usize>() <= lie.len());
    }

    #[test]
    fn query_any_host(host in any::<String>(), port in any::<u16>(), id in any::<u16>()) {
        // header, one length byte per label, the name, root, type and class
        if let Ok(q) = tlsa_query(&host, port, id) {
            prop_assert!(q.len() <= 12 + 254 + 1 + 4 + 8);
        }
    }

    #[test]
    fn signed_list_text(
        s in any::<String>(), now in any::<u64>(), cut in any::<usize>(), flip in any::<usize>()
    ) {
        let f = Fake::default();
        let _ = verify_list(&f, &s, &[0u8; 32], now);
        let payload = br#"{"expires":"2099-01-01T00:00:00Z","entries":[{"host":"a.org","paths":["/x"]}]}"#;
        let hex: String = payload.iter().map(|b| format!("{b:02x}")).collect();
        let doc = format!(r#"{{"payload":"{hex}","signature":"{hex}"}}"#);
        let _ = verify_list(&f, &text(&mangle(doc.as_bytes(), cut, flip)), &[0u8; 32], now);
    }

    #[test]
    fn deprecation_gossip(
        reply in any::<String>(), body in "[0-9a-f]{0,200}", sig in "[0-9a-f]{0,200}",
        req in any::<String>(), junk in proptest::collection::vec(any::<u8>(), 0..400)
    ) {
        let f = Fake::default();
        // usign public key line: base64("Ed" + 8-byte key number + 32-byte key); the fake base64 is hex
        let pk: String = [b"Ed".as_slice(), &[0u8; 8], &[0u8; 32]].concat().iter().map(|b| format!("{b:02x}")).collect();
        let mut l = DeprecationList::new(&f, &pk).unwrap();
        let _ = l.apply(&f, &body, &sig);
        let _ = l.apply(&f, &reply, &sig);
        let _ = l.accept_gossip(&f, &reply);
        let _ = l.accept_gossip(&f, &text(&junk));
        let _ = l.gossip_reply(&req);
        prop_assert!(l.gossip_reply(&req).len() < 1_000_000);
        let _ = DeprecationList::new(&f, &reply);
    }
}

struct No;
impl Verifier for No {
    fn verify(&self, _: &str, _: &str, _: &str, _: &str) -> Option<String> {
        Some("W1AW".into())
    }
}
impl SessionOpener for No {
    fn open(&self, _: &str, _: &str, _: &str, _: u64) -> Result<(String, String), SessionRefused> {
        Ok(("s".into(), "p".into()))
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn login_targets(t in any::<String>(), site in any::<String>(), cut in any::<usize>(), flip in any::<usize>()) {
        let f = Fake::default();
        let ch = Challenges::default();
        let _ = respond(&t, &site, &ch, &No, &No, &f, 100);
        let good = "/.ham/login?serial=0a1b&nonce=00&sig=aabb&epk=04ff";
        let m = text(&mangle(good.as_bytes(), cut, flip));
        let _ = respond(&m, &site, &ch, &No, &No, &f, 100);
    }
}
