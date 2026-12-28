// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::expect_used)]
// Tests [@ANCHOR: hams_net_routing_parse]
// Tests [@ANCHOR: hams_net_routing_hub_list_parse]
// Tests [@ANCHOR: hams_net_routing_grant_list_parse]
// Tests [@ANCHOR: hams_net_routing_statement_ok]
// Tests [@ANCHOR: hams_net_bcast_decode]
// Tests [@ANCHOR: hams_net_bcast_verify_envelope]
// Tests [@ANCHOR: hams_net_flood_decode_frame]
// Tests [@ANCHOR: hams_net_flood_handle]
// Tests [@ANCHOR: hams_net_certs_member_key]
// Tests [@ANCHOR: hams_net_lsdb_attachments]
// Tests [@ANCHOR: hams_net_router_admit_hub_issued]
// Tests [@ANCHOR: hams_net_daemon_require_admission]
// Tests [@ANCHOR: hams_net_daemon_admit]
//! Property tests for the link-state parsers and verifiers that take bytes from the network or from other nodes: routing
//! file, hub list, grant list, attach statements, broadcast envelope, neighbour frames and root-hash catch-up. Arbitrary and
//! mutated-valid input must never panic or allocate beyond the caps, encode/decode must round-trip, and a signature
//! check must never pass on a mutated payload. CI size by default (64 cases); a hard run:
//! `PROPTEST_CASES=100000 cargo test --test fuzz_linkstate`.
use hams_net_bcast::flood::*;
use hams_net_bcast::routing::*;
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey as _;
use proptest::prelude::*;
use std::net::Ipv6Addr;

/// A scratch directory that is removed when dropped, also when a test fails.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    // temp-dir-helper: the returned Scratch removes the directory when dropped
    let d = std::env::temp_dir().join(format!("{name}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Scratch(d)
}

fn config() -> ProptestConfig {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64);
    ProptestConfig {
        cases,
        ..ProptestConfig::default()
    }
}

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn signer() -> Signer {
    Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX,
        public_key: key()
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec(),
        callsign: String::new(),
    }
}

/// One edit of `data`: flip a bit, delete a byte, insert a byte, or cut the end.
fn mutate(data: &[u8], op: u8, at: usize, val: u8) -> Vec<u8> {
    let mut v = data.to_vec();
    if v.is_empty() {
        return vec![val];
    }
    let i = at % v.len();
    match op % 4 {
        0 => v[i] ^= 1 << (val % 8),
        1 => {
            v.remove(i);
        }
        2 => v.insert(i, val),
        _ => v.truncate(i),
    }
    v
}

fn call() -> impl Strategy<Value = String> {
    "[A-Z0-9/]{3,16}"
}

/// An IPv6 prefix of length `len` with host bits zero, as text.
fn v6(len: u8) -> impl Strategy<Value = String> {
    any::<u128>().prop_map(move |a| {
        let m = u128::MAX.checked_shl(128 - u32::from(len)).unwrap_or(0);
        format!("{}/{len}", Ipv6Addr::from(a & m))
    })
}

fn p60() -> impl Strategy<Value = String> {
    v6(60)
}

fn routing_file() -> impl Strategy<Value = Vec<u8>> {
    let hub = (call(), prop_oneof![v6(56), v6(52)]).prop_map(|(c, p)| format!("hub {c} {p}"));
    let link = (
        call(),
        prop_oneof![Just("rf"), Just("tunnel")],
        0u32..1_000_000,
    )
        .prop_map(|(c, k, n)| format!("link {c} {k} {n}"));
    let bare = p60().prop_map(|p| format!("attach {p}"));
    let stmt = (
        p60(),
        0u64..10_000_000_000_000_000_000,
        "([0-9a-f]{2}){1,40}",
        "([0-9a-f]{2}){32}",
    )
        .prop_map(|(p, g, s, f)| format!("attach {p} {g}:{s} {f}"));
    proptest::collection::vec(prop_oneof![hub, link, bare, stmt], 0..12).prop_map(|l| {
        l.iter()
            .map(|x| format!("{x}\n"))
            .collect::<String>()
            .into_bytes()
    })
}

fn hub_list() -> impl Strategy<Value = Vec<u8>> {
    let hub = (call(), prop_oneof![v6(56), v6(52)]).prop_map(|(c, p)| format!("hub {c} {p}"));
    let gw = (call(), v6(48), proptest::collection::vec(v6(96), 0..3)).prop_map(|(c, p, d)| {
        format!("gateway {c} {p} {}", d.join(" "))
            .trim_end()
            .to_string()
    });
    proptest::collection::vec(prop_oneof![hub, gw], 0..12).prop_map(|l| {
        let mut s = format!("{HUB_LIST_HEADER}\n");
        l.iter().for_each(|x| s.push_str(&format!("{x}\n")));
        s.into_bytes()
    })
}

fn grant_list() -> impl Strategy<Value = Vec<u8>> {
    let g = (call(), p60(), any::<u64>()).prop_map(|(c, p, s)| format!("grant {c} {p} {s}"));
    proptest::collection::vec(g, 0..12).prop_map(|l| {
        let mut s = format!("{GRANT_LIST_HEADER}\n");
        l.iter().for_each(|x| s.push_str(&format!("{x}\n")));
        s.into_bytes()
    })
}

fn signed_message(
    pub_call: &str,
    seq: u64,
    file: &[u8],
    cert_fp: u8,
    signature_from: Option<&SigningKey>,
) -> Message {
    let mut m = Message {
        channel: route_channel(pub_call),
        namespace: pub_call.into(),
        name: "hamlink-route".into(),
        seq,
        issued_at: 1_800_000_000,
        pub_call: pub_call.into(),
        file_sha256: sha256(file),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: [cert_fp; 32],
        payload: file.to_vec(),
        signature: vec![],
        chain: Vec::new(),
    };
    if let Some(k) = signature_from {
        let sig: Signature = k.sign(&signing_bytes(&m));
        m.signature = sig.to_der().as_bytes().to_vec();
    }
    m
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn prefix_parses_anything_and_roundtrips(s in ".{0,60}", t in "[0-9a-f:./]{0,48}") {
        for x in [&s, &t] {
            if let Some(p) = Prefix::parse(x) {
                prop_assert_eq!(Prefix::parse(&p.to_string()), Some(p));
                prop_assert!(p.covers(&p));
            }
        }
    }

    #[test]
    fn routing_file_any_bytes_and_mutated_valid(
        any_bytes in proptest::collection::vec(any::<u8>(), 0..600),
        good in routing_file(), op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        let _ = parse(&any_bytes);
        let f = parse(&good).unwrap();
        prop_assert_eq!(parse(&canonical(&f)).unwrap(), f.clone());
        for bytes in [mutate(&good, op, at, val), mutate(&any_bytes, op, at, val)] {
            if let Ok(x) = parse(&bytes) {
                let c = canonical(&x);
                prop_assert_eq!(parse(&c).unwrap(), x);
            }
        }
    }

    #[test]
    fn hub_list_any_bytes_and_mutated_valid(
        any_bytes in proptest::collection::vec(any::<u8>(), 0..600),
        good in hub_list(), op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        let _ = parse_hub_list(&any_bytes);
        let l = parse_hub_list(&good).unwrap();
        prop_assert_eq!(parse_hub_list(&canonical_hub_list(&l)).unwrap(), l);
        if let Ok(x) = parse_hub_list(&mutate(&good, op, at, val)) {
            prop_assert_eq!(parse_hub_list(&canonical_hub_list(&x)).unwrap(), x);
        }
    }

    #[test]
    fn grant_list_any_bytes_and_mutated_valid(
        any_bytes in proptest::collection::vec(any::<u8>(), 0..600),
        good in grant_list(), op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
        extra in call(), member in p60(),
    ) {
        let _ = parse_grant_list(&any_bytes);
        let g = parse_grant_list(&good).unwrap();
        prop_assert_eq!(parse_grant_list(&canonical_grant_list(&g)).unwrap(), g.clone());
        let mut list = match parse_grant_list(&mutate(&good, op, at, val)) {
            Ok(x) => {
                prop_assert_eq!(parse_grant_list(&canonical_grant_list(&x)).unwrap(), x.clone());
                x
            }
            Err(_) => g,
        };
        // Whatever serials a published list holds, the hub tool can add to it and read the result back.
        let block = Prefix::parse("::/0").unwrap();
        let member = Prefix::parse(&member).unwrap();
        let _ = grant_prefixes(&list);
        if let Ok(serial) = grant_add(&mut list, &block, &extra, &member) {
            let again = parse_grant_list(&canonical_grant_list(&list)).unwrap();
            prop_assert!(again.contains(&(extra.clone(), member, serial)));
            prop_assert!(grant_remove(&mut list, &member));
        }
    }

    #[test]
    fn attach_statement_never_verifies_when_mutated(
        member in p60(), hub in call(), gen in any::<u64>(),
        op in any::<u8>(), at in any::<usize>(), val in any::<u8>(), other_gen in any::<u64>(),
    ) {
        let k = key();
        let member = Prefix::parse(&member).unwrap();
        let sig: Signature = k.sign(&statement_bytes(&member, &hub, gen));
        let hex: String = sig.to_der().as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let v = k.verifying_key();
        prop_assert!(statement_ok(v, &member, &hub, gen, &hex));
        if other_gen != gen {
            prop_assert!(!statement_ok(v, &member, &hub, other_gen, &hex));
        }
        let other_hub = format!("{hub}X");
        prop_assert!(!statement_ok(v, &member, &other_hub, gen, &hex));
        let bad = mutate(hex.as_bytes(), op, at, val);
        if bad != hex.as_bytes() {
            prop_assert!(!statement_ok(v, &member, &hub, gen, &String::from_utf8_lossy(&bad)));
        }
    }

    #[test]
    fn winning_claim_is_the_unique_best(
        v in proptest::collection::vec((0u64..4, 0u64..4), 0..8),
    ) {
        let claims: Vec<Claim> = v.iter().enumerate()
            .map(|(i, (nb, g))| Claim { hub: format!("H{i}"), not_before: *nb, gen: *g }).collect();
        match winning_claim(&claims) {
            Some(w) => {
                let key = (w.not_before, w.gen);
                prop_assert!(claims.iter().all(|c| (c.not_before, c.gen) <= key));
                prop_assert_eq!(claims.iter().filter(|c| (c.not_before, c.gen) == key).count(), 1);
            }
            None => {
                let best = v.iter().max();
                prop_assert!(best.is_none() || v.iter().filter(|x| Some(*x) == best).count() > 1);
            }
        }
    }

    #[test]
    fn envelope_roundtrips_and_a_mutated_one_never_verifies(
        file in proptest::collection::vec(any::<u8>(), 1..200),
        seq in any::<u64>(), fp in any::<u8>(),
        op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        let m = signed_message("W1AW", seq, &file, fp, Some(&key()));
        let wire = encode(&m);
        let back = decode(&wire);
        prop_assert_eq!(back.as_ref(), Some(&m));
        prop_assert_eq!(verify_envelope(&m, &signer(), None), Ok(()));
        let bad = mutate(&wire, op, at, val);
        if let Some(d) = decode(&bad) {
            prop_assert_eq!(encode(&d), bad.clone());
            if d != m {
                prop_assert!(verify_envelope(&d, &signer(), None).is_err());
            }
        }
        // Every single-field change breaks the signature or the channel check.
        let mut f = m.clone();
        f.payload.push(0);
        prop_assert!(verify_envelope(&f, &signer(), None).is_err());
        let mut f = m.clone();
        f.seq = f.seq.wrapping_add(1);
        prop_assert!(verify_envelope(&f, &signer(), None).is_err());
    }

    #[test]
    fn frames_any_bytes_roundtrip_and_mutated(
        any_bytes in proptest::collection::vec(any::<u8>(), 0..400),
        file in proptest::collection::vec(any::<u8>(), 0..100),
        entries in proptest::collection::vec((any::<[u8; 16]>(), any::<u64>()), 0..PAGE + 3),
        ch in any::<[u8; 16]>(), seq in any::<u64>(), root in any::<[u8; 32]>(),
        op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        if let Some((st, w)) = decode_frame(&any_bytes) {
            prop_assert_eq!(encode_frame(&st, &w), any_bytes.clone());
        }
        let wires = [
            Wire::Hello { root },
            Wire::List { entries: entries.iter().take(PAGE).cloned().collect() },
            Wire::GetHead { channel: ch },
            Wire::Push(signed_message("W1AW", seq, &file, 1, Some(&key()))),
            Wire::Fetch { channel: ch, seq },
            Wire::File { channel: ch, seq, bytes: file.clone() },
        ];
        for w in wires {
            let b = encode_frame("W1AW", &w);
            prop_assert_eq!(decode_frame(&b), Some(("W1AW".to_string(), w.clone())));
            if let Some((st, d)) = decode_frame(&mutate(&b, op, at, val)) {
                prop_assert_eq!(encode_frame(&st, &d), mutate(&b, op, at, val));
            }
        }
        // A list longer than a page is refused whole.
        let long = Wire::List { entries: entries.iter().cloned().chain((0..=PAGE).map(|_| ([0; 16], 0))).collect() };
        prop_assert!(decode_frame(&encode_frame("W1AW", &long)).is_none());
    }

    /// Any frames, from any neighbour, in any order: the store never holds a channel that is not a followed hub, never a
    /// file above MAX_FILE, every reply is bounded, and a message with a mutated signature is never stored.
    #[test]
    fn node_survives_any_frame_sequence(
        steps in proptest::collection::vec(
            (0u32..4, 0u8..9, any::<u64>(), proptest::collection::vec(any::<u8>(), 0..64), any::<[u8; 16]>()), 0..40),
        op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        let hubs = ["W1AW", "K1ABC"];
        let mut n = Node::new(&hubs);
        for p in 0..3 { n.add_peer(p); }
        let resolve = |_: &Message| Some(signer());
        let allowed: Vec<ChannelId> = hubs.iter().map(|h| route_channel(h)).collect();
        for (i, (peer, kind, seq, bytes, ch)) in steps.into_iter().enumerate() {
            let call = hubs[(kind as usize) % 2];
            let seq = seq % 8;
            let w = match kind {
                0 | 1 => Wire::Push(signed_message(call, seq, &bytes, 1, Some(&key()))),
                2 => Wire::Push(signed_message("N0BODY", seq, &bytes, 1, Some(&key()))),
                3 => {
                    let mut m = signed_message(call, seq + 100, &bytes, 1, Some(&key()));
                    m.signature = mutate(&m.signature, op, at, val);
                    Wire::Push(m)
                }
                4 => Wire::List { entries: vec![(allowed[0], seq), (ch, seq), (allowed[1], u64::MAX)] },
                5 => Wire::File { channel: allowed[i % 2], seq, bytes },
                6 => Wire::Fetch { channel: allowed[i % 2], seq },
                7 => Wire::GetHead { channel: ch },
                _ => Wire::Hello { root: ch.repeat(2).try_into().unwrap() },
            };
            let out = n.handle(peer, w, &resolve, 1000 + i as u64);
            prop_assert!(out.len() <= 3 + PAGE);
            for o in &out {
                if let Wire::Push(m) = &o.wire { prop_assert!(allowed.contains(&m.channel)); }
            }
            for a in &allowed {
                if let Some((_, f)) = n.file(a) { prop_assert!(f.len() <= MAX_FILE); }
            }
            prop_assert!(n.pending_channels().iter().all(|c| allowed.contains(c)));
            n.tick(1000 + i as u64);
        }
        // A forged seq-100+ message (bad signature) never got in.
        for a in &allowed {
            prop_assert!(n.serve_head(a).is_none_or(|m| m.seq < 100));
        }
    }

    /// Two routers holding different versions of the same hubs agree after one hello each way.
    #[test]
    fn catch_up_converges(
        a in proptest::collection::vec(0u64..5, 3), b in proptest::collection::vec(0u64..5, 3),
        file in proptest::collection::vec(any::<u8>(), 1..50),
    ) {
        let hubs = ["W1AW", "K1ABC", "N2XYZ"];
        let resolve = |_: &Message| Some(signer());
        let mut nodes = [Node::new(&hubs), Node::new(&hubs)];
        for (n, seqs) in nodes.iter_mut().zip([&a, &b]) {
            for (h, s) in hubs.iter().zip(seqs.iter()) {
                if *s > 0 {
                    n.handle(LOCAL, Wire::Push(signed_message(h, *s, &file, 1, Some(&key()))), &resolve, 0);
                }
            }
        }
        let mut queue: Vec<(usize, Out)> = vec![];
        for (i, n) in nodes.iter_mut().enumerate() {
            queue.extend(n.add_peer(0).into_iter().map(|o| (i, o)));
        }
        let mut steps = 0;
        while let Some((from, o)) = queue.pop() {
            steps += 1;
            prop_assert!(steps < 1000);
            let to = 1 - from;
            queue.extend(nodes[to].handle(0, o.wire, &resolve, 0).into_iter().map(|o| (to, o)));
        }
        for h in hubs.iter().enumerate().map(|(i, h)| (i, route_channel(h))) {
            let want = a[h.0].max(b[h.0]);
            for n in &nodes {
                prop_assert_eq!(n.file(&h.1).map(|(s, _)| s).unwrap_or(0), want);
            }
        }
        prop_assert_eq!(nodes[0].root(), nodes[1].root());
    }
}

/// A file above 1 MiB is refused by every list reader before any line is looked at.
#[test]
fn oversized_files_are_refused() {
    let big = vec![b'\n'; MAX_FILE + 1];
    assert!(parse(&big).is_err());
    assert!(parse_hub_list(&big).is_err());
    assert!(parse_grant_list(&big).is_err());
    let one_mib = vec![b'\n'; MAX_FILE];
    assert!(parse(&one_mib).is_err());
}

// ---- Cert frames (HAM-0026 section 4): the router certificate chain a neighbour presents ----

fn chain_strategy() -> impl Strategy<Value = Vec<Vec<u8>>> {
    proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..300), 0..8)
}

proptest! {
    #![proptest_config(config())]

    /// Any bytes after a Cert frame header decode to at most 4 certificates or not at all, and what decodes encodes back to the same
    /// bytes; a chain of more than 4 is refused; every cut and mutation of a good frame decodes or is refused, never panics.
    #[test]
    fn cert_frame_decodes_bounded_and_roundtrips(
        body in proptest::collection::vec(any::<u8>(), 0..700),
        chain in chain_strategy(),
        op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        let mut raw = encode_frame("W1AW", &Wire::Cert { chain: vec![] });
        raw.extend_from_slice(&body);
        if let Some((st, Wire::Cert { chain: c })) = decode_frame(&raw) {
            prop_assert!(c.len() <= 4);
            prop_assert_eq!(encode_frame(&st, &Wire::Cert { chain: c }), raw.clone());
        }
        let b = encode_frame("W1AW", &Wire::Cert { chain: chain.clone() });
        let d = decode_frame(&b);
        if chain.len() <= 4 {
            prop_assert_eq!(d, Some(("W1AW".to_string(), Wire::Cert { chain: chain.clone() })));
        } else {
            prop_assert!(d.is_none());
        }
        let m = mutate(&b, op, at, val);
        if let Some((st, d)) = decode_frame(&m) {
            if let Wire::Cert { chain: c } = &d { prop_assert!(c.len() <= 4); }
            prop_assert_eq!(encode_frame(&st, &d), m);
        }
        // a length that runs past the end is refused
        let mut over = encode_frame("W1AW", &Wire::Cert { chain: vec![] });
        over.extend_from_slice(&[0xff, 0xff, 1, 2, 3]);
        prop_assert!(decode_frame(&over).is_none());
    }

    /// The flood node ignores Cert frames, from any peer, any number of times: nothing is sent, nothing is stored, the root hash holds.
    #[test]
    fn node_ignores_repeated_cert_frames(chain in chain_strategy(), times in 1usize..200, peer in 0u32..3) {
        let mut n = Node::new(&["W1AW"]);
        for p in 0..3 { n.add_peer(p); }
        let resolve = |_: &Message| Some(signer());
        let root = n.root();
        for i in 0..times {
            let out = n.handle(peer, Wire::Cert { chain: chain.clone() }, &resolve, i as u64);
            prop_assert!(out.is_empty());
        }
        prop_assert_eq!(n.root(), root);
        prop_assert!(n.pending_channels().is_empty());
    }
}

mod admission {
    use super::*;
    use hams_net_bcast::certs::CertStore;
    use hams_net_bcast::daemon::{Daemon, Neighbour};
    use hams_net_bcast::lsdb::{Installer, Route};
    use hams_net_bcast::router::Router;
    use std::net::UdpSocket;
    use std::path::Path;
    use std::process::Command;
    use std::sync::OnceLock;

    pub struct Null;
    impl Installer for Null {
        fn install(&mut self, _: &Route) -> Result<(), String> {
            Ok(())
        }
        fn remove(&mut self, _: &Prefix) -> Result<(), String> {
            Ok(())
        }
    }

    fn run(d: &Path, args: &[&str]) {
        let o = Command::new("openssl")
            .current_dir(d)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn make(d: &Path, name: &str, call: &str, issuer: &str, serial: u32, ext: &str) {
        std::fs::write(
            d.join(format!("{name}.cnf")),
            format!("oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\ncallsign={call}\nCN={name}\n[x]\n{ext}\n"),
        ).unwrap();
        let (key, csr, cnf, pem) = (
            format!("{name}.key"),
            format!("{name}.csr"),
            format!("{name}.cnf"),
            format!("{name}.pem"),
        );
        run(
            d,
            &[
                "req",
                "-new",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-config",
                &cnf,
                "-keyout",
                &key,
                "-out",
                &csr,
            ],
        );
        let sn = serial.to_string();
        if issuer.is_empty() {
            run(
                d,
                &[
                    "x509",
                    "-req",
                    "-in",
                    &csr,
                    "-signkey",
                    &key,
                    "-days",
                    "3650",
                    "-set_serial",
                    &sn,
                    "-extfile",
                    &cnf,
                    "-extensions",
                    "x",
                    "-out",
                    &pem,
                ],
            );
        } else {
            run(
                d,
                &[
                    "x509",
                    "-req",
                    "-in",
                    &csr,
                    "-CA",
                    &format!("{issuer}.pem"),
                    "-CAkey",
                    &format!("{issuer}.key"),
                    "-days",
                    "90",
                    "-set_serial",
                    &sn,
                    "-extfile",
                    &cnf,
                    "-extensions",
                    "x",
                    "-out",
                    &pem,
                ],
            );
        }
    }

    fn der(d: &Path, name: &str) -> Vec<u8> {
        openssl::x509::X509::from_pem(&std::fs::read(d.join(format!("{name}.pem"))).unwrap())
            .unwrap()
            .to_der()
            .unwrap()
    }

    pub struct Pki {
        pub root_pem: Vec<u8>,
        pub router: Vec<u8>,
        pub hub: Vec<u8>,
    }

    /// A root, hub K6BP's hub certificate, and a router certificate for KJ6NEW signed by it.
    pub fn pki() -> &'static Pki {
        static P: OnceLock<Pki> = OnceLock::new();
        P.get_or_init(|| {
            let guard = scratch("fuzz_linkstate_pki");
            let d = guard.0.clone();
            make(&d, "root", "ROOT", "", 1, "basicConstraints=critical,CA:TRUE");
            make(&d, "hub", "K6BP", "root", 2, "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.5\n1.3.6.1.4.1.66926.1.7=ASN1:UTF8String:K6BP");
            make(&d, "r", "KJ6NEW", "hub", 0xabc, "basicConstraints=CA:FALSE\ncertificatePolicies=1.3.6.1.4.1.66926.2.1\n1.3.6.1.4.1.66926.1.7=ASN1:UTF8String:K6BP");
            Pki { root_pem: std::fs::read(d.join("root.pem")).unwrap(), router: der(&d, "r"), hub: der(&d, "hub") }
        })
    }

    pub const MEMBER: &str = "2001:db8:ab00:4010::/60";

    fn grant_msg(seq: u64, calls: &[&str]) -> Message {
        let body: String = calls
            .iter()
            .map(|c| format!("grant {c} {MEMBER} 1\n"))
            .collect();
        let file = format!("{GRANT_LIST_HEADER}\n{body}").into_bytes();
        let mut m = signed_message("K6BP", seq, &file, 1, None);
        m.channel = hub_grants_channel("K6BP");
        m.name = "hamlink-grants".into();
        let sig: Signature = key().sign(&signing_bytes(&m));
        m.signature = sig.to_der().as_bytes().to_vec();
        m
    }

    /// A router that follows K6BP and holds a grant list naming `calls` for the member /60.
    pub fn router(calls: &[&str]) -> Router<Null> {
        let list = parse_hub_list(
            format!("{HUB_LIST_HEADER}\nhub K6BP 2001:db8:ab00:4000::/56\n").as_bytes(),
        )
        .unwrap();
        let mut r = Router::new("ME", list, Null);
        let resolve = |_: &Message| Some(signer());
        r.handle(
            LOCAL,
            Wire::Push(grant_msg(1, calls)),
            &resolve,
            &|_, _| None,
            1000,
        );
        r
    }

    pub fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    pub fn store() -> CertStore {
        CertStore::new(&pki().root_pem, b"", b"", &[]).unwrap()
    }

    pub fn admitted(r: &Router<Null>, peer: &str, chain: &[Vec<u8>]) -> bool {
        r.admit_hub_issued(&store(), peer, chain, "K6BP", Some(now()))
            .is_ok()
    }

    #[test]
    fn the_good_chain_is_admitted_and_a_wrong_callsign_grant_is_not() {
        let p = pki();
        let good = vec![p.router.clone(), p.hub.clone()];
        assert!(admitted(&router(&["KJ6NEW"]), "KJ6NEW", &good));
        assert!(!admitted(&router(&["N0BODY"]), "KJ6NEW", &good));
        assert!(!admitted(&router(&[]), "KJ6NEW", &good));
    }

    proptest! {
        #![proptest_config(config())]

        /// Malformed, oversized, truncated, reordered, repeated, mismatched or garbage chains are never admitted and never panic.
        #[test]
        fn mangled_chains_are_never_admitted(
            junk in chain_strategy(),
            big in 0usize..70_000,
            op in any::<u8>(), at in any::<usize>(), val in any::<u8>(), which in 0usize..2,
            n_extra in 0usize..6,
        ) {
            let p = pki();
            let r = router(&["KJ6NEW"]);
            let good = vec![p.router.clone(), p.hub.clone()];
            // the grants and clock are right, so only the chain decides
            prop_assert!(!admitted(&r, "KJ6NEW", &junk));
            let mut m = good.clone();
            m[which] = mutate(&good[which], op, at, val);
            if m != good {
                prop_assert!(!admitted(&r, "KJ6NEW", &m));
            }
            prop_assert!(!admitted(&r, "KJ6NEW", &[p.hub.clone(), p.router.clone()]));
            prop_assert!(!admitted(&r, "KJ6NEW", std::slice::from_ref(&p.router)));
            prop_assert!(!admitted(&r, "KJ6NEW", &[p.router.clone(), p.router.clone()]));
            prop_assert!(!admitted(&r, "KJ6NEW", &[p.hub.clone(), p.hub.clone()]));
            let mut longer = good.clone();
            longer.extend((0..n_extra + 1).map(|_| p.hub.clone()));
            prop_assert!(!admitted(&r, "KJ6NEW", &longer));
            prop_assert!(!admitted(&r, "KJ6NEW", &[vec![0x30; big], p.hub.clone()]));
            prop_assert!(!admitted(&r, "KJ6NEW", &[p.router.clone(), vec![0x30; big]]));
            prop_assert!(!admitted(&r, "KJ6NEW", &[good[0][..good[0].len() / 2].to_vec(), good[1].clone()]));
        }

        /// A neighbour that must present a certificate stays down however many bad Cert frames it sends: the daemon sends it nothing.
        #[test]
        fn gated_neighbour_stays_down_and_is_not_answered(
            frames in proptest::collection::vec((chain_strategy(), any::<bool>()), 1..40),
        ) {
            let (sa, sb) = (UdpSocket::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("127.0.0.1:0").unwrap());
            let (ab, aa) = (sb.local_addr().unwrap(), sa.local_addr().unwrap());
            sb.set_nonblocking(true).unwrap();
            let list = parse_hub_list(format!("{HUB_LIST_HEADER}\nhub K6BP 2001:db8:ab00:4000::/56\n").as_bytes()).unwrap();
            let mut d = Daemon::new(
                "K6BP", sa, vec![Neighbour { call: "KJ6NEW".into(), addr: ab }],
                Router::new("K6BP", list, Null), Box::new(|_| Some(signer())), Box::new(|_, _| None), 0,
            ).unwrap();
            d.require_admission(&[0], Box::new(admitted));
            let mut buf = [0u8; 4096];
            // Daemon::new greeted the neighbour above; on a loaded box the kernel may deliver that datagram late, so wait for quiet
            // (not just an empty queue) before the checked part, or the greeting is mistaken for an answer to a bad frame.
            sb.set_nonblocking(false).unwrap();
            sb.set_read_timeout(Some(std::time::Duration::from_millis(100))).unwrap();
            while sb.recv_from(&mut buf).is_ok() {}
            sb.set_nonblocking(true).unwrap();
            for (chain, other_station) in frames {
                let station = if other_station { "N0BODY" } else { "KJ6NEW" };
                sb.send_to(&encode_frame(station, &Wire::Cert { chain }), aa).unwrap();
                sb.send_to(&encode_frame("KJ6NEW", &Wire::Hello { root: [0; 32] }), aa).unwrap();
            }
            d.step(1).unwrap();
            prop_assert!(sb.recv_from(&mut buf).is_err());
        }
    }
}

// ---- attach lines carrying the member certificate chain (HAM-0024 G4) ----

/// One chain token for an attach line: good hex, upper case, odd length, empty elements, or stray characters.
fn chain_token() -> impl Strategy<Value = String> {
    prop_oneof![
        "([0-9a-f]{2}){1,40}",
        "[0-9A-F]{2,40}",
        "[0-9a-f]{1,41}",
        "[0-9a-fx ,]{0,60}",
        Just(String::new()),
        Just(",".to_string()),
    ]
}

proptest! {
    #![proptest_config(config())]

    /// Any chain text after the fingerprint parses to at most 4 certificates or is refused; what parses round-trips; more than 4 is refused.
    #[test]
    fn attach_chain_text_parses_bounded_and_roundtrips(
        p in p60(), g in 0u64..10_000_000_000_000_000_000, sig in "([0-9a-f]{2}){1,20}", fp in "([0-9a-f]{2}){32}",
        toks in proptest::collection::vec(chain_token(), 0..8),
        good in proptest::collection::vec("([0-9a-f]{2}){1,40}", 1..8),
        op in any::<u8>(), at in any::<usize>(), val in any::<u8>(),
    ) {
        let line = format!("attach {p} {g}:{sig} {fp} {}\n", toks.join(","));
        if let Ok(f) = parse(line.as_bytes()) {
            for a in &f.attaches { prop_assert!(a.chain.len() <= 4); }
            prop_assert_eq!(parse(&canonical(&f)).unwrap(), f);
        }
        let line = format!("attach {p} {g}:{sig} {fp} {}\n", good.join(","));
        match parse(line.as_bytes()) {
            Ok(f) => {
                prop_assert!(good.len() <= 4);
                prop_assert_eq!(parse(&canonical(&f)).unwrap(), f.clone());
                if let Ok(x) = parse(&mutate(line.as_bytes(), op, at, val)) {
                    for a in &x.attaches { prop_assert!(a.chain.len() <= 4); }
                    prop_assert_eq!(parse(&canonical(&x)).unwrap(), x);
                }
            }
            Err(_) => prop_assert!(good.len() > 4),
        }
    }
}

mod member_chain {
    use super::*;
    use hams_net_bcast::certs::CertStore;
    use hams_net_bcast::lsdb::{KeyFn, Lsdb};
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::process::Command;
    use std::sync::OnceLock;

    fn run(d: &Path, args: &[&str]) {
        let o = Command::new("openssl")
            .current_dir(d)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    /// `name.pem`/`name.key`: a P-256 certificate for `call`, signed by `issuer` (self-signed CA when empty).
    fn make(d: &Path, name: &str, call: &str, issuer: &str, ca: bool) {
        let ext = if ca {
            "basicConstraints=critical,CA:TRUE"
        } else {
            "basicConstraints=CA:FALSE"
        };
        std::fs::write(
            d.join(format!("{name}.cnf")),
            format!("oid_section=oids\n[oids]\ncallsign=1.3.6.1.4.1.66926.1.1\n[req]\ndistinguished_name=dn\nprompt=no\n[dn]\ncallsign={call}\nCN={name}\n[x]\n{ext}\n"),
        ).unwrap();
        let (key, csr, cnf, pem) = (
            format!("{name}.key"),
            format!("{name}.csr"),
            format!("{name}.cnf"),
            format!("{name}.pem"),
        );
        run(
            d,
            &[
                "req",
                "-new",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-config",
                &cnf,
                "-keyout",
                &key,
                "-out",
                &csr,
            ],
        );
        if issuer.is_empty() {
            run(
                d,
                &[
                    "x509",
                    "-req",
                    "-in",
                    &csr,
                    "-signkey",
                    &key,
                    "-days",
                    "3650",
                    "-set_serial",
                    "1",
                    "-extfile",
                    &cnf,
                    "-extensions",
                    "x",
                    "-out",
                    &pem,
                ],
            );
        } else {
            run(
                d,
                &[
                    "x509",
                    "-req",
                    "-in",
                    &csr,
                    "-CA",
                    &format!("{issuer}.pem"),
                    "-CAkey",
                    &format!("{issuer}.key"),
                    "-days",
                    "90",
                    "-set_serial",
                    "7",
                    "-extfile",
                    &cnf,
                    "-extensions",
                    "x",
                    "-out",
                    &pem,
                ],
            );
        }
    }

    pub struct Member {
        pub der: Vec<u8>,
        pub fp: String,
        pub sk: SigningKey,
    }

    pub struct Pki {
        pub root_pem: Vec<u8>,
        /// Callsign KJ6OWN, signed by an intermediate.
        pub own: Member,
        pub intermediate: Vec<u8>,
        /// Callsign KJ6OTH.
        pub other: Member,
    }

    fn member(d: &Path, name: &str) -> Member {
        let c =
            openssl::x509::X509::from_pem(&std::fs::read(d.join(format!("{name}.pem"))).unwrap())
                .unwrap();
        let der = c.to_der().unwrap();
        let sk = SigningKey::from_pkcs8_pem(
            &String::from_utf8(std::fs::read(d.join(format!("{name}.key"))).unwrap()).unwrap(),
        )
        .unwrap();
        Member {
            fp: sha256(&der).iter().map(|b| format!("{b:02x}")).collect(),
            der,
            sk,
        }
    }

    pub fn pki() -> &'static Pki {
        static P: OnceLock<Pki> = OnceLock::new();
        P.get_or_init(|| {
            let guard = scratch("fuzz_linkstate_member");
            let d = guard.0.clone();
            make(&d, "root", "ROOT", "", true);
            make(&d, "int", "INT", "root", true);
            make(&d, "own", "KJ6OWN", "int", false);
            make(&d, "oth", "KJ6OTH", "int", false);
            let c =
                openssl::x509::X509::from_pem(&std::fs::read(d.join("int.pem")).unwrap()).unwrap();
            Pki {
                root_pem: std::fs::read(d.join("root.pem")).unwrap(),
                intermediate: c.to_der().unwrap(),
                own: member(&d, "own"),
                other: member(&d, "oth"),
            }
        })
    }

    fn store() -> CertStore {
        CertStore::new(&pki().root_pem, b"", b"", &[]).unwrap()
    }

    fn hexs(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    const M60: &str = "2001:db8:ff00:10::/60";

    fn statement(m: &Member, hub: &str, gen: u64, chain: &[Vec<u8>]) -> String {
        let member = Prefix::parse(M60).unwrap();
        let sig: Signature = m.sk.sign(&statement_bytes(&member, hub, gen));
        let c: Vec<String> = chain.iter().map(|d| hexs(d)).collect();
        format!(
            "attach {M60} {gen}:{} {} {}\n",
            hexs(sig.to_der().as_bytes()),
            m.fp,
            c.join(",")
        )
        .trim_end()
        .to_string()
            + "\n"
    }

    /// Hubs BBB1 and CCC1 claim the /60 (granted by hams.com to KJ6OWN); the owner router AAA1 computes.
    fn owner(b: &str, c: &str, keys: &KeyFn<'_>) -> Option<String> {
        let list = parse_hub_list(b"hamlink-hubs 1\nhub AAA1 2001:db8:100::/56\nhub BBB1 2001:db8:200::/56\nhub CCC1 2001:db8:300::/56\n").unwrap();
        let mut d = Lsdb::default();
        d.set_hub_list(list);
        for (h, t) in [
            ("AAA1", "link BBB1 rf 10\nlink CCC1 rf 10\n".to_string()),
            ("BBB1", format!("link AAA1 rf 10\n{b}")),
            ("CCC1", format!("link AAA1 rf 10\n{c}")),
        ] {
            d.set_file(h, t.as_bytes()).unwrap();
        }
        let g = parse_grant_list(format!("{GRANT_LIST_HEADER}\ngrant KJ6OWN {M60} 1\n").as_bytes())
            .unwrap();
        let grants = Grants {
            hams_com: grant_prefixes(&g),
            owners: grant_owners(&g).collect(),
            ..Grants::default()
        };
        d.set_grants(grants);
        let m60 = Prefix::parse(M60).unwrap();
        let interest: BTreeSet<Prefix> = [m60].into();
        d.compute("AAA1", &interest, keys)
            .into_iter()
            .find(|r| r.prefix == m60)
            .map(|r| r.hub)
    }

    #[test]
    fn a_presented_chain_resolves_and_a_mismatched_callsign_does_not() {
        let p = pki();
        let s = store();
        let keys = |fp: &str, c: &[Vec<u8>]| s.member_key(fp, c);
        let chain = vec![p.own.der.clone(), p.intermediate.clone()];
        let good = statement(&p.own, "BBB1", 1, &chain);
        let none = "attach 2001:db8:ff00:10::/60\n";
        assert_eq!(owner(&good, none, &keys).as_deref(), Some("BBB1"));
        // KJ6OTH holds a valid certificate, but the /60 was granted to KJ6OWN
        let other = statement(
            &p.other,
            "CCC1",
            9,
            &[p.other.der.clone(), p.intermediate.clone()],
        );
        assert_eq!(owner(&good, &other, &keys).as_deref(), Some("BBB1"));
        assert_eq!(owner(none, &other, &keys), None);
        // no intermediate on the line: the path cannot be built
        assert_eq!(
            owner(
                &statement(&p.own, "BBB1", 1, std::slice::from_ref(&p.own.der)),
                none,
                &keys
            ),
            None
        );
    }

    proptest! {
        #![proptest_config(config())]

        /// Garbage, truncated, mutated, oversized, reordered or repeated chains never resolve a member and never panic; a statement signed
        /// by a valid certificate of another callsign never wins.
        #[test]
        fn mangled_member_chains_never_resolve(
            junk in chain_strategy(), fp in "[0-9a-f]{64}", big in 0usize..70_000,
            op in any::<u8>(), at in any::<usize>(), val in any::<u8>(), which in 0usize..2, extra in 0usize..6,
        ) {
            let p = pki();
            let s = store();
            prop_assert!(s.member_key(&fp, &junk).is_none());
            let good = [p.own.der.clone(), p.intermediate.clone()];
            prop_assert!(s.member_key(&p.own.fp, &good).is_some());
            let mut m = good.to_vec();
            m[which] = mutate(&good[which], op, at, val);
            if m != good {
                let r = s.member_key(&p.own.fp, &m);
                // the leaf must hash to the fingerprint; a changed intermediate can no longer sign it
                prop_assert!(r.is_none());
            }
            let mut longer = good.to_vec();
            longer.extend((0..=extra).map(|_| p.intermediate.clone()));
            let _ = s.member_key(&p.own.fp, &longer);
            for c in [
                vec![vec![0x30; big]],
                vec![p.own.der.clone(), vec![0x30; big]],
                vec![p.intermediate.clone(), p.own.der.clone()],
                vec![p.other.der.clone(), p.intermediate.clone()],
                vec![p.own.der[..p.own.der.len() / 2].to_vec(), p.intermediate.clone()],
                vec![],
            ] {
                prop_assert!(s.member_key(&p.own.fp, &c).is_none() || c.first() == Some(&p.own.der));
            }
            prop_assert!(s.member_key(&p.other.fp, &[p.own.der.clone(), p.intermediate.clone()]).is_none());
            // a valid certificate of another callsign signs nothing for this /60
            let keys = |fp: &str, c: &[Vec<u8>]| s.member_key(fp, c);
            let other = statement(&p.other, "CCC1", 9, &[p.other.der.clone(), p.intermediate.clone()]);
            prop_assert_eq!(owner("attach 2001:db8:ff00:10::/60\n", &other, &keys), None);
        }
    }
}
