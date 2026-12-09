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
use proptest::prelude::*;
use std::net::Ipv6Addr;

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
        for i in 0..2 {
            queue.extend(nodes[i].add_peer(0).into_iter().map(|o| (i, o)));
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
