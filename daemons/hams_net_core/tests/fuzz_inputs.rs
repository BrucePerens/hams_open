#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Structured malformed input for every `hams_net_core` entry point that takes peer or network bytes: the login query, the signed
//! whitelist, the signed deprecation list and its gossip, DNS answers, directory answers, prefixes and the policy text. Each case must
//! end in a value or a clean refusal: no panic, no hang, no unauthenticated sign-in, no unbounded growth. The generator is a seeded
//! xorshift, so a failure replays exactly (the seed is in the message). Same shape as `ham_proxy/tests/fuzz_*.rs`.
mod common;
use common::Fake;
use hams_net_core::crypto::{BadKey, Crypto};
use hams_net_core::dane::{parse_tlsa, tlsa_matches, tlsa_query};
use hams_net_core::deprecation::DeprecationList;
use hams_net_core::directory::{parse_hubs, parse_lookup, Prefix60, Record};
use hams_net_core::login::{
    respond, Challenges, SessionOpener, SessionRefused, Verifier, TTL_SECS,
};
use hams_net_core::peers::{LinkType, PeerTable, Wg};
use hams_net_core::policy::{log_line, Whitelist};
use hams_net_core::signed_list::{parse_utc, verify_list};
use hams_net_core::siit::Block;
use std::net::Ipv6Addr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

const NASTY: [u8; 16] = [
    0, b'\r', b'\n', b' ', b'\t', b':', b';', b'%', b'&', b'#', b'"', b'\'', b'<', b'>', 0x80, 0xff,
];
const ROUNDS: usize = 4000;
const LIMITS: [u64; 8] = [
    0,
    1,
    u32::MAX as u64,
    i64::MAX as u64 - 1,
    i64::MAX as u64,
    i64::MAX as u64 + 1,
    u64::MAX - 1,
    u64::MAX,
];

fn mutate(r: &mut Rng, seed: &[u8], other: &[u8]) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..1 + r.below(6) {
        match r.below(8) {
            0 if !v.is_empty() => {
                let i = r.below(v.len());
                v[i] ^= 1 << r.below(8);
            }
            1 => {
                let i = r.below(v.len() + 1);
                v.insert(i, *r.pick(&NASTY));
            }
            2 if !v.is_empty() => {
                let a = r.below(v.len());
                let b = (a + 1 + r.below(8)).min(v.len());
                v.drain(a..b);
            }
            3 if !v.is_empty() => {
                let a = r.below(v.len());
                let b = (a + 1 + r.below(16)).min(v.len());
                let dup = v[a..b].to_vec();
                for _ in 0..1 + r.below(40) {
                    v.splice(a..a, dup.clone());
                }
            }
            4 => v.truncate(r.below(v.len() + 1)),
            5 if !other.is_empty() => {
                let i = r.below(v.len() + 1);
                let a = r.below(other.len());
                let b = (a + 1 + r.below(24)).min(other.len());
                v.splice(i..i, other[a..b].iter().copied());
            }
            6 => {
                let i = r.below(v.len() + 1);
                let run = vec![*r.pick(b"9fA<[\r0"); 1 + r.below(300)];
                v.splice(i..i, run);
            }
            _ => v.push(r.below(256) as u8),
        }
    }
    v
}

/// A mutated seed as text (lossy, so the string parsers see replacement characters and NULs, not only ASCII).
fn mutate_text(r: &mut Rng, seeds: &[&str]) -> String {
    let s = *r.pick(seeds);
    let o = *r.pick(seeds);
    String::from_utf8_lossy(&mutate(r, s.as_bytes(), o.as_bytes())).into_owned()
}

/// Runs `f` and fails when it takes longer than `limit` (a hang or a quadratic blow-up), naming the case.
fn within<T>(limit: Duration, what: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    assert!(t.elapsed() < limit, "{what} took {:?}", t.elapsed());
    out
}

/// `Fake` with a random source that never repeats (Fake's counter is one byte and wraps after 256 nonces).
#[derive(Default)]
struct Counting(Fake, AtomicU64);
impl Crypto for Counting {
    fn sha256(&self, d: &[u8]) -> Option<Vec<u8>> {
        self.0.sha256(d)
    }
    fn sha512(&self, d: &[u8]) -> Option<Vec<u8>> {
        self.0.sha512(d)
    }
    fn ed25519_verify(&self, k: &[u8], s: &[u8], m: &[u8]) -> Result<bool, BadKey> {
        self.0.ed25519_verify(k, s, m)
    }
    fn base64_encode(&self, d: &[u8]) -> String {
        self.0.base64_encode(d)
    }
    fn base64_decode(&self, t: &str) -> Option<Vec<u8>> {
        self.0.base64_decode(t)
    }
    fn random16(&self) -> Option<[u8; 16]> {
        Some((u128::from(self.1.fetch_add(1, Ordering::SeqCst))).to_be_bytes())
    }
}

// ---- login ----

/// Vouches for any serial: the worst a hams.com reply or cache could do, so only the nonce stands between a peer and a session.
struct Anyone(&'static str);
impl Verifier for Anyone {
    fn verify(&self, _s: &str, _n: &str, _a: &str, _g: &str) -> Option<String> {
        Some(self.0.into())
    }
}
struct Nobody;
impl Verifier for Nobody {
    fn verify(&self, _s: &str, _n: &str, _a: &str, _g: &str) -> Option<String> {
        None
    }
}
struct Opens;
impl SessionOpener for Opens {
    fn open(
        &self,
        c: &str,
        _p: &str,
        _n: &str,
        _t: u64,
    ) -> Result<(String, String), SessionRefused> {
        Ok((format!("sid-{c}"), "beef".into()))
    }
}

const LOGIN_SEEDS: [&str; 6] = [
    "/.ham/login",
    "/.ham/login?",
    "/.ham/login?serial=ab&nonce=00000000000000000000000000000000&sig=0102",
    "/.ham/login?serial=ab&nonce=00000000000000000000000000000000&sig=0102&epk=04ab",
    "/.ham/login?sig=&serial=&nonce=&epk=",
    "/.ham/login?serial=ab&serial=cd&nonce=ff&nonce=00&sig=01&sig=02&epk=zz",
];

fn ok200(out: &[u8]) -> bool {
    out.starts_with(b"HTTP/1.1 200")
}

// Tests [@ANCHOR: hams_net_core_login_respond]
#[test]
fn login_query_fuzz_never_signs_in_without_an_issued_nonce() {
    let mut r = Rng(0x0010_6117);
    let c = Fake::default();
    for round in 0..ROUNDS {
        let ch = Challenges::default();
        let q = mutate_text(&mut r, &LOGIN_SEEDS);
        let now = *r.pick(&LIMITS);
        // Nothing was issued: even a verifier that vouches for everyone must not sign anybody in.
        let out = within(Duration::from_secs(2), &q, || {
            respond(&q, "site.example", &ch, &Anyone("W1AW"), &Opens, &c, now)
        });
        if let Some(o) = out {
            let issued = q.split_once('?').is_none_or(|x| x.1.is_empty());
            assert!(
                !ok200(&o) || issued,
                "seed round {round}: signed in with no challenge: {q:?}"
            );
            assert!(!o.windows(4).any(|w| w == b"\r\n\r\n") || o.starts_with(b"HTTP/1.1 "));
        }
    }
}

#[test]
fn login_unauthenticated_peer_is_refused_with_a_valid_nonce() {
    let mut r = Rng(0x0010_6118);
    let c = Fake::default();
    for _ in 0..ROUNDS {
        let ch = Challenges::default();
        let now = *r.pick(&LIMITS);
        let issued = respond("/.ham/login", "s", &ch, &Nobody, &Opens, &c, now).unwrap();
        assert!(ok200(&issued));
        let nonce = "00".repeat(16);
        let sig = String::from_utf8_lossy(&mutate(&mut r, b"0102", b"ab")).into_owned();
        let q = format!(
            "/.ham/login?serial=ab&nonce={nonce}&sig={sig}&epk={}",
            r.below(2) * 4
        );
        let out = respond(&q, "s", &ch, &Nobody, &Opens, &c, now).unwrap();
        assert!(!ok200(&out), "unauthenticated peer signed in: {q:?}");
    }
}

#[test]
fn login_replay_reorder_and_late_answers_are_refused() {
    for now in LIMITS {
        let c = Fake::default();
        let ch = Challenges::default();
        respond("/.ham/login", "s", &ch, &Anyone("W1AW"), &Opens, &c, now).unwrap();
        let q = format!("/.ham/login?serial=ab&nonce={}&sig=0102", "00".repeat(16));
        let late = now.saturating_add(TTL_SECS + 1);
        if late - now > TTL_SECS {
            let out = respond(&q, "s", &ch, &Anyone("W1AW"), &Opens, &c, late).unwrap();
            assert!(!ok200(&out), "an expired challenge answered at {late}");
        }
        // Whatever happened to it, it is spent now: a second answer is a replay.
        respond(&q, "s", &ch, &Anyone("W1AW"), &Opens, &c, now);
        let out = respond(&q, "s", &ch, &Anyone("W1AW"), &Opens, &c, now).unwrap();
        assert!(!ok200(&out), "a spent challenge answered again at {now}");
    }
    // An answer before any challenge, and a challenge answered twice in the permitted window.
    let c = Fake::default();
    let ch = Challenges::default();
    let q = format!("/.ham/login?serial=ab&nonce={}&sig=0102", "00".repeat(16));
    assert!(!ok200(
        &respond(&q, "s", &ch, &Anyone("W1AW"), &Opens, &c, 5).unwrap()
    ));
    respond("/.ham/login", "s", &ch, &Anyone("W1AW"), &Opens, &c, 5).unwrap();
    assert!(ok200(
        &respond(&q, "s", &ch, &Anyone("W1AW"), &Opens, &c, 6).unwrap()
    ));
    assert!(!ok200(
        &respond(&q, "s", &ch, &Anyone("W1AW"), &Opens, &c, 6).unwrap()
    ));
}

#[test]
fn login_challenge_table_is_bounded_at_every_clock_value() {
    let c = Counting::default();
    for now in LIMITS {
        let ch = Challenges::default();
        let mut issued = 0usize;
        for _ in 0..5000 {
            if ch.issue(&c, now).is_ok() {
                issued += 1;
            }
        }
        assert!(issued <= 1024, "{issued} challenges outstanding at {now}");
    }
}

#[test]
fn login_callsigns_that_could_break_a_header_or_json_never_sign_in() {
    let bad = [
        "\"",
        "a\"b",
        "a\r\nX: y",
        "a\nb",
        "a b",
        "\u{0}",
        "ä",
        "a\\b",
        "a}b",
        "<script>",
        "a\u{202e}b",
    ];
    for call in bad {
        let (c, ch) = (Fake::default(), Challenges::default());
        let nonce = "00".repeat(16);
        respond("/.ham/login", "s", &ch, &Nobody, &Opens, &c, 1).unwrap();
        let q = format!("/.ham/login?serial=ab&nonce={nonce}&sig=0102");
        // `Anyone` wants a 'static str; leak one per case (a handful of bytes in a test).
        let call: &'static str = Box::leak(call.to_string().into_boxed_str());
        let out = respond(&q, "s", &ch, &Anyone(call), &Opens, &c, 2).unwrap();
        assert!(!ok200(&out), "callsign {call:?} signed in");
    }
}

// ---- signed whitelist ----

fn sig_ok(msg: &[u8]) -> String {
    msg.iter().map(|b| format!("{b:02x}")).collect()
}

fn list_doc(payload: &str) -> String {
    format!(
        "{{\"payload\":\"{}\",\"signature\":\"{}\"}}",
        sig_ok(payload.as_bytes()),
        sig_ok(payload.as_bytes())
    )
}

#[test]
fn signed_list_fuzz_ends_in_a_whitelist_or_an_error() {
    let mut r = Rng(0x0051_6011);
    let c = Fake::default();
    let seeds = [
        list_doc(
            r#"{"version":1,"expires":"2999-01-01T00:00:00Z","entries":[{"host":"a.example","paths":["/x"]},{"host":"b.example"}]}"#,
        ),
        list_doc(r#"{"expires":"2999-01-01T00:00:00Z","entries":[]}"#),
        r#"{"payload":"","signature":""}"#.to_string(),
        "[]".to_string(),
        "{}".to_string(),
    ];
    let refs: Vec<&str> = seeds.iter().map(String::as_str).collect();
    let key = [7u8; 32];
    let mut accepted_garbage = 0;
    for _ in 0..ROUNDS {
        let text = mutate_text(&mut r, &refs);
        let now = *r.pick(&LIMITS);
        let out = within(Duration::from_secs(2), &text, || {
            verify_list(&c, &text, &key, now)
        });
        if let Ok(w) = out {
            // The mutation can only be accepted if the payload and signature still agree (both are hex of the same bytes).
            let _ = w.permits_path("a.example", "/x/../y");
            accepted_garbage += 1;
        }
    }
    assert!(accepted_garbage < ROUNDS);
    // Wrong key length is a clean refusal, not a panic; deeply nested JSON is refused, not recursed into.
    assert!(verify_list(&c, &seeds[0], &[1, 2, 3], 1).is_err());
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(verify_list(&c, &list_doc(&deep), &key, 1).is_err());
    assert!(verify_list(&c, &deep, &key, 1).is_err());
}

#[test]
fn signed_list_expiry_at_the_integer_limits() {
    let c = Fake::default();
    let key = [7u8; 32];
    let doc = list_doc(r#"{"expires":"2030-01-01T00:00:00Z","entries":[]}"#);
    let at = parse_utc("2030-01-01T00:00:00Z").unwrap();
    for (now, ok) in [
        (0, true),
        (at - 1, true),
        (at, false),
        (at + 1, false),
        (i64::MAX as u64, false),
        (u64::MAX, false),
    ] {
        assert_eq!(verify_list(&c, &doc, &key, now).is_ok(), ok, "now {now}");
    }
}

// ---- deprecation list and gossip ----

struct Sig(Fake);
fn fake_sig(msg: &[u8]) -> Vec<u8> {
    use std::hash::{DefaultHasher, Hash, Hasher};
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
fn dep_list(c: &Sig) -> DeprecationList {
    DeprecationList::new(c, &hex(&[b"Ed".as_slice(), &[9; 8], &[7; 32]].concat())).unwrap()
}
fn full(seq: u64) -> String {
    format!(
        r#"{{"entries":[{{"key":"K{seq}","prefixes":["2001:db8::/48"]}}],"kind":"full","seq":{seq}}}"#
    )
}
fn delta(from: u64, seq: u64) -> String {
    format!(
        r#"{{"add":[{{"key":"K{seq}"}}],"from":{from},"kind":"delta","remove":["K{from}"],"seq":{seq}}}"#
    )
}

// Tests [@ANCHOR: hams_net_core_deprecation_apply]
// Tests [@ANCHOR: hams_net_core_deprecation_accept_gossip]
// Tests [@ANCHOR: hams_net_core_deprecation_gossip_reply]
#[test]
fn deprecation_documents_fuzz_never_panic_and_unsigned_ones_change_nothing() {
    let mut r = Rng(0xDE9);
    let c = Sig(Fake::default());
    let seeds = [
        full(3),
        delta(3, 4),
        full(0),
        delta(0, 0),
        full(u64::MAX),
    ];
    let refs: Vec<&str> = seeds.iter().map(String::as_str).collect();
    let mut l = dep_list(&c);
    for _ in 0..ROUNDS {
        let json = mutate_text(&mut r, &refs);
        let (b, s) = signed(&json);
        let _ = l.apply(&c, &b, &s);
        // The same body with a garbled signature, a wrong key number, or text that is not base64.
        let before = (l.seq(), l.entries());
        let bad_sig = mutate_text(&mut r, &[s.as_str()]);
        if bad_sig != s {
            assert!(
                l.apply(&c, &b, &bad_sig).is_none(),
                "a forged signature applied"
            );
        }
        assert_eq!(before, (l.seq(), l.entries()));
        let _ = l.apply(&c, &mutate_text(&mut r, &[b.as_str()]), &s);
    }
    for seq in LIMITS {
        let mut l = dep_list(&c);
        let (b, s) = signed(&full(seq));
        let _ = l.apply(&c, &b, &s);
        let _ = l.gossip_reply(&format!("HAMS-GOSSIP {seq}"));
        let _ = l.gossip_request();
    }
    for q in [
        "",
        "HAMS-GOSSIP",
        "HAMS-GOSSIP -1",
        "HAMS-GOSSIP 1 2",
        "HAMS-GOSSIP 99999999999999999999999",
        "\u{0}\u{ff}",
    ] {
        assert_eq!(dep_list(&c).gossip_reply(q), "");
    }
}

#[test]
fn deprecation_replayed_and_reordered_documents_are_refused() {
    let c = Sig(Fake::default());
    let mut l = dep_list(&c);
    let ap = |l: &mut DeprecationList, j: &str| {
        let (b, s) = signed(j);
        l.apply(&c, &b, &s)
    };
    assert!(ap(&mut l, &full(1)).is_some());
    assert!(ap(&mut l, &delta(2, 3)).is_none(), "a delta with a gap");
    assert!(ap(&mut l, &delta(1, 2)).is_some());
    assert!(ap(&mut l, &delta(1, 2)).is_none(), "a replayed delta");
    assert!(ap(&mut l, &full(1)).is_none(), "an older full list");
    assert_eq!(l.seq(), 2);
}

#[test]
fn deprecation_gossip_fuzz_and_chain_bounds() {
    let mut r = Rng(0x6055);
    let c = Sig(Fake::default());
    let mut src = dep_list(&c);
    let ap = |l: &mut DeprecationList, j: &str| {
        let (b, s) = signed(j);
        l.apply(&c, &b, &s)
    };
    ap(&mut src, &full(1));
    for n in 1..40 {
        ap(&mut src, &delta(n, n + 1));
    }
    let reply = src.gossip_reply("HAMS-GOSSIP 0");
    assert!(!reply.is_empty());
    let mut dst = dep_list(&c);
    assert_eq!(dst.accept_gossip(&c, &reply).len(), 40);
    assert_eq!(dst.seq(), src.seq());
    // Mutated replies: lines are skipped, never an error, and a received chain is never longer than the size cap.
    let refs = [
        reply.as_str(),
        "full 0 zz zz\ndelta 1 a b c d\n",
        "\n\n\n",
        "full\n",
        "delta  \n",
    ];
    for _ in 0..ROUNDS {
        let t = mutate_text(&mut r, &refs);
        let mut d = dep_list(&c);
        let _ = within(Duration::from_secs(2), "accept_gossip", || {
            d.accept_gossip(&c, &t)
        });
        assert!(d.seq() <= src.seq());
    }
    let huge = "x".repeat(10_000_000);
    let mut d = dep_list(&c);
    within(Duration::from_secs(2), "huge reply", || {
        d.accept_gossip(&c, &huge)
    });
    let multibyte = "é".repeat(200_000);
    d.accept_gossip(&c, &multibyte);
}

// ---- DNS, DANE ----

#[test]
fn dns_answers_fuzz_never_panic_or_loop() {
    let mut r = Rng(0xD45);
    let q = tlsa_query("site.ham", 443, 7);
    // A response: header (1 question, 1 answer), the question, a compressed-name answer with a TLSA rdata.
    let mut resp = vec![0, 7, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
    resp.extend_from_slice(&q[12..]);
    resp.extend_from_slice(&[0xC0, 12, 0, 52, 0, 1, 0, 0, 0, 60, 0, 6, 3, 0, 1, 1, 2, 3]);
    assert_eq!(parse_tlsa(&resp).len(), 1);
    let looped = {
        let mut p = vec![0, 7, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        p.extend_from_slice(&[0xC0, 12, 0, 52, 0, 1]);
        p
    };
    let seeds: [&[u8]; 3] = [&resp, &looped, &q];
    for _ in 0..ROUNDS * 2 {
        let s = *r.pick(&seeds);
        let o = *r.pick(&seeds);
        let m = mutate(&mut r, s, o);
        let recs = within(Duration::from_secs(1), "parse_tlsa", || parse_tlsa(&m));
        for rec in &recs {
            let _ = tlsa_matches(&Fake::default(), &m, std::slice::from_ref(rec));
        }
    }
    for _ in 0..ROUNDS {
        let len = r.below(300);
        let junk: Vec<u8> = (0..len).map(|_| r.below(256) as u8).collect();
        let _ = parse_tlsa(&junk);
    }
    // No records, or only the wrong kind, never pins a certificate.
    assert!(!tlsa_matches(&Fake::default(), b"cert", &[]));
    assert!(!tlsa_matches(
        &Fake::default(),
        b"cert",
        &[
            (3, 1, 0, b"cert".to_vec()),
            (2, 0, 0, b"cert".to_vec()),
            (3, 0, 9, b"cert".to_vec())
        ]
    ));
    assert!(!tlsa_matches(
        &Fake::default(),
        b"cert",
        &[(3, 0, 1, vec![])]
    ));
}

// ---- directory, prefixes, SIIT ----

#[test]
fn directory_answers_fuzz_end_in_a_record_or_an_error() {
    let mut r = Rng(0xD1);
    let rec = r#"{"callsign":"W1AW","prefix60":"2001:db8::/60","public_key":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=","endpoint":"192.0.2.1:51820","interest":["W1","7"]}"#;
    let seeds = [
        format!(
            r#"{{"result":{{"status":"success",{}}}}}"#,
            &rec[1..rec.len() - 1]
        ),
        format!(r#"{{"status":"success","hubs":[{rec},{rec}]}}"#),
        r#"{"status":"refused"}"#.to_string(),
        r#"{"result":null}"#.to_string(),
        "[]".to_string(),
    ];
    let refs: Vec<&str> = seeds.iter().map(String::as_str).collect();
    for _ in 0..ROUNDS {
        let t = mutate_text(&mut r, &refs);
        let _ = within(Duration::from_secs(2), "parse_lookup", || parse_lookup(&t));
        let _ = parse_hubs(&t);
    }
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(parse_lookup(&deep).is_err() && parse_hubs(&deep).is_err());
}

#[test]
fn prefix_and_siit_fuzz_never_panic() {
    let mut r = Rng(0x51);
    let seeds = [
        "2001:db8::/60",
        "2001:db8:0:10::/60",
        "::/60",
        "::/48",
        "64:ff9b::/48",
        "2001:db8::1/60",
        "/60",
        "::/0060",
        "::/+60",
    ];
    for _ in 0..ROUNDS * 2 {
        let s = mutate_text(&mut r, &seeds);
        if let Ok(p) = Prefix60::parse(&s) {
            // What parsed prints back to the same prefix.
            assert_eq!(Prefix60::parse(&p.to_string()).unwrap(), p);
            let a = Ipv6Addr::from((r.next() as u128) << 64 | r.next() as u128);
            let _ = p.contains(a);
        }
        if let Ok(b) = Block::parse(&s) {
            let a = Ipv6Addr::from((r.next() as u128) << 64 | r.next() as u128);
            let _ = b.extract(a);
            let e = b.embed(r.next() as u16, std::net::Ipv4Addr::from(r.next() as u32));
            assert_eq!(
                b.extract(e).map(|x| x.1),
                Ok(std::net::Ipv4Addr::from(
                    u32::from_be_bytes([0; 4]) | (u128::from(e) as u32)
                ))
            );
        }
    }
}

// ---- peers ----

struct Wg0;
impl Wg for Wg0 {
    fn add_peer(&mut self, _i: &str, _k: &str, _e: &str, _p: Prefix60) -> Result<(), String> {
        Ok(())
    }
    fn remove_peer(&mut self, _i: &str, _k: &str) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn peer_table_fuzz_clock_limits_and_unknown_destinations() {
    let mut r = Rng(0x9EE);
    let lookup = |a: Ipv6Addr| {
        // A directory that answers a /60 not containing the destination for some, nothing for others, a real one for a few.
        match u128::from(a) % 3 {
            0 => None,
            1 => Some(Record {
                callsign: "W1AW".into(),
                prefix60: Prefix60::parse("2001:db8:ffff:fff0::/60").unwrap(),
                public_key: "k".into(),
                endpoint: "e".into(),
                interest: vec![],
            }),
            _ => Some(Record {
                callsign: "W1AW".into(),
                prefix60: Prefix60::parse(&format!(
                    "{}/60",
                    Ipv6Addr::from(u128::from(a) & !0u128 << 68)
                ))
                .unwrap(),
                public_key: format!("k{}", u128::from(a) >> 68),
                endpoint: "e".into(),
                interest: vec![],
            }),
        }
    };
    assert!(PeerTable::new(lookup, Wg0, "wg0", LinkType::Rf).is_err());
    let mut t = PeerTable::new(lookup, Wg0, "wg0", LinkType::Internet).unwrap();
    let clocks = [
        0.0,
        1.0,
        -1.0,
        f64::MAX,
        f64::MIN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        1e300,
    ];
    for _ in 0..ROUNDS {
        let a = Ipv6Addr::from((r.next() as u128) << 64 | r.next() as u128);
        let _ = t.on_packet(a, *r.pick(&clocks));
        if r.below(10) == 0 {
            let _ = t.expire(*r.pick(&clocks));
        }
    }
}

// ---- policy ----

#[test]
fn whitelist_and_station_id_fuzz() {
    let mut r = Rng(0x501);
    let seeds = [
        "example.org\n*.example.net # c\n",
        "*.\n*.*\n#\n\u{0}\n",
        "a.ham",
    ];
    for _ in 0..ROUNDS {
        let w = Whitelist::parse(&mutate_text(&mut r, &seeds));
        let h = mutate_text(
            &mut r,
            &[
                "example.org",
                "a.example.net.",
                "x.ham",
                "EXAMPLE.ORG..",
                "evil-example.org",
            ],
        );
        let p = mutate_text(
            &mut r,
            &[
                "/",
                "/a/b",
                "/a/%2e%2e/b",
                "/a/..;x/b",
                "/a%00",
                "/%",
                "/%zz",
                "/a?/../b#/..",
                "\\..\\",
            ],
        );
        let _ = w.permits(&h);
        let _ = w.permits_path(&h, &p);
    }
    let mut w = Whitelist::default();
    w.add_site(
        "Site.Example",
        vec!["/api".into(), "/".into(), String::new()],
    );
    for bad in [
        "/api/../etc",
        "/api/%2e%2e/etc",
        "/api/%2E%2E/etc",
        "/api/..;/etc",
        "/api\\..\\etc",
        "/api/./../x",
        "/api/x%00",
        "/apix/..",
    ] {
        assert!(
            !w.permits_path("site.example", bad) || bad == "/apix/..",
            "{bad}"
        );
    }
    let mut w = Whitelist::default();
    w.add_site("site.example", vec!["/api".into()]);
    for bad in [
        "/api/../etc",
        "/api/%2e%2e/etc",
        "/api/..;/etc",
        "/api\\..\\etc",
        "/apix",
        "/ap",
        "api",
        "",
        "/api/x%00",
    ] {
        assert!(
            !w.permits_path("site.example", bad),
            "{bad:?} passed an /api-only entry"
        );
    }
    assert!(!Whitelist::parse("*.\n").permits("anything"));
    assert!(log_line(0, "", "h", "s").is_none() && log_line(0, " \t", "h", "s").is_none());
}
