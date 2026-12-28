//! Routing file, hub list and grant coverage tests (HAM-0024 sections 4 and 7).
#![allow(clippy::unwrap_used)]
use hams_net_bcast::routing::*;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};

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

fn p(s: &str) -> Prefix {
    Prefix::parse(s).unwrap()
}

const FP: &str = "aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899";

// Tests [@ANCHOR: hams_net_routing_parse]
// Tests [@ANCHOR: hams_net_routing_canonical]
// Tests [@ANCHOR: hams_net_routing_file]
// Tests [@ANCHOR: hams_net_routing_attach]
// Tests [@ANCHOR: hams_net_routing_link_kind]
// Tests [@ANCHOR: hams_net_routing_lines]
// Tests [@ANCHOR: hams_net_routing_join_sorted]
#[test]
fn a_routing_file_round_trips_and_is_sorted() {
    let src = format!(
        "link W1AW tunnel 100\nhub K6BP 2001:db8:ab00:4000::/56\nattach 2001:db8:ab80:1000::/60 7:3045ab {FP}\nlink N0CALL rf 10\nattach 2001:db8:ab80:2000::/60\n"
    );
    let f = parse(src.as_bytes()).unwrap();
    assert_eq!(f.hubs.len(), 1);
    assert_eq!(f.links.len(), 2);
    assert_eq!(f.attaches.len(), 2);
    let c = canonical(&f);
    assert_eq!(
        String::from_utf8(c.clone()).unwrap(),
        format!(
            "attach 2001:db8:ab80:1000::/60 7:3045ab {FP}\nattach 2001:db8:ab80:2000::/60\nhub K6BP 2001:db8:ab00:4000::/56\nlink N0CALL rf 10\nlink W1AW tunnel 100\n"
        )
    );
    assert_eq!(parse(&c).unwrap(), f);
    assert_eq!(canonical(&parse(&c).unwrap()), c);
    assert!(parse(b"").unwrap().hubs.is_empty());
}

// Tests [@ANCHOR: hams_net_routing_parse]
// Tests [@ANCHOR: hams_net_routing_error]
#[test]
fn an_endpoint_address_or_any_stray_text_refuses_the_file() {
    for bad in [
        "hub K6BP 2001:db8::1\n",
        "link K6BP tunnel 100 203.0.113.5\n",
        "link K6BP tunnel 100 203.0.113.5:51820\n",
        "endpoint K6BP 203.0.113.5:51820\n",
        "attach 2001:db8:ab80:1000::/60 203.0.113.5\n",
        "hub K6BP 2001:db8:ab00:4001::/56\n",
        "hub K6BP 2001:db8::/129\n",
        "link K6BP rf ten\n",
        "link K6BP radio 10\n",
        "attach 2001:db8:ab80:1000::/56\n",
        "attach 2001:db8:ab80:1000::/60 7:zz FP\n",
        "attach 2001:db8:ab80:1000::/60 x:3045ab aabb\n",
        "hub  K6BP 2001:db8:ab00:4000::/56\n",
        "hub k6bp 2001:db8:ab00:4000::/56\n",
        "hub K6BP 2001:db8:ab00:4000::/56",
        "\n",
    ] {
        assert!(parse(bad.as_bytes()).is_err(), "accepted {bad:?}");
    }
    let e = parse(b"hub K6BP 2001:db8:ab00:4000::/56\nlink K6BP rf 10 1.2.3.4\n").unwrap_err();
    assert_eq!(e.line, 2);
    assert!(parse(&vec![b'x'; (1 << 20) + 1]).is_err());
}

// Tests [@ANCHOR: hams_net_routing_prefix_parse]
// Tests [@ANCHOR: hams_net_routing_prefix_covers]
// Tests [@ANCHOR: hams_net_routing_prefix]
// Tests [@ANCHOR: hams_net_routing_prefix_network]
#[test]
fn a_prefix_needs_a_length_no_host_bits_and_covers_its_own_range() {
    assert!(Prefix::parse("2001:db8::").is_none());
    assert!(Prefix::parse("2001:db8::/").is_none());
    assert!(Prefix::parse("10.0.0.1/8").is_none());
    assert_eq!(p("10.0.0.0/8").to_string(), "10.0.0.0/8");
    assert!(p("::/0").covers(&p("2001:db8::/32")));
    let hub = p("2001:db8:ab00:4000::/56");
    assert!(hub.covers(&p("2001:db8:ab00:4010::/60")));
    assert!(hub.covers(&hub));
    assert!(!hub.covers(&p("2001:db8:ab00:4100::/60")));
    assert!(!hub.covers(&p("2001:db8:ab00::/48")));
    assert!(!p("10.0.0.0/8").covers(&p("::/0")));
    assert!(p("10.0.0.0/8").covers(&p("10.1.0.0/16")));
}

// Tests [@ANCHOR: hams_net_routing_two_way]
#[test]
fn a_link_counts_only_when_both_ends_list_each_other() {
    let a = parse(b"link W1AW rf 10\n").unwrap();
    let b = parse(b"link K6BP rf 10\n").unwrap();
    let c = parse(b"link N0CALL rf 10\n").unwrap();
    assert!(two_way("K6BP", &a, "W1AW", &b));
    assert!(!two_way("K6BP", &a, "W1AW", &c));
}

const HUBS: &str = "hamlink-hubs 1\ngateway W1AW 2001:db8:ab10::/48 2001:db8:ab01:0:0:5::/96 2001:db8:ab01:0:0:2::/96\ngateway W2XX 2001:db8:ab11::/48\nhub K6BP 2001:db8:ab00:4000::/56\nhub N0CALL 2001:db8:ab00:5000::/52\n";

// Tests [@ANCHOR: hams_net_routing_hub_list_parse]
// Tests [@ANCHOR: hams_net_routing_hub_list_canonical]
// Tests [@ANCHOR: hams_net_routing_hub_list]
#[test]
fn a_hub_list_round_trips_and_keeps_the_canonical_bytes() {
    let l = parse_hub_list(HUBS.as_bytes()).unwrap();
    assert_eq!(l.hubs.len(), 2);
    assert_eq!(l.gateways.len(), 2);
    let out = String::from_utf8(canonical_hub_list(&l)).unwrap();
    // the same bytes as the hams_com test `test_the_hub_list_text_is_canonical_and_a_change_is_a_small_delta`
    assert_eq!(
        out,
        "hamlink-hubs 1\ngateway W1AW 2001:db8:ab10::/48 2001:db8:ab01::2:0:0/96 2001:db8:ab01::5:0:0/96\ngateway W2XX 2001:db8:ab11::/48\nhub K6BP 2001:db8:ab00:4000::/56\nhub N0CALL 2001:db8:ab00:5000::/52\n"
    );
    assert_eq!(parse_hub_list(out.as_bytes()).unwrap(), l);
    assert_eq!(
        canonical_hub_list(&parse_hub_list(out.as_bytes()).unwrap()),
        out.as_bytes()
    );
    // no hub left is still a file
    let empty = canonical_hub_list(&HubList::default());
    assert_eq!(empty, b"hamlink-hubs 1\n");
    assert_eq!(parse_hub_list(&empty).unwrap(), HubList::default());
    for bad in [
        "",
        "hub K6BP 2001:db8:ab00:4000::/56\n",
        "hamlink-hubs 2\nhub K6BP 2001:db8:ab00:4000::/56\n",
        "hamlink-hubs 1\nhub K6BP 2001:db8:ab00:4000::/60\n",
        "hamlink-hubs 1\nhub K6BP 10.0.0.0/7\n",
        "hamlink-hubs 1\nhub K6BP 10.0.0.1/24\n",
        "hamlink-hubs 1\ngateway W1AW 2001:db8:ab10::/56\n",
        "hamlink-hubs 1\ngateway W1AW 2001:db8:ab10::/48 2001:db8:ab01::/64\n",
        "hamlink-hubs 1\nlink K6BP rf 10\n",
    ] {
        assert!(parse_hub_list(bad.as_bytes()).is_err(), "accepted {bad:?}");
    }
}

// Tests [@ANCHOR: hams_net_routing_hub_list_parse]
#[test]
fn a_hub_block_may_be_an_ipv4_prefix_of_a_delegated_block() {
    let l = parse_hub_list(
        b"hamlink-hubs 1\nhub K6BP 44.1.0.0/16\nhub N0CALL 2001:db8:ab00:5000::/52\n",
    )
    .unwrap();
    assert!(l
        .hubs
        .iter()
        .any(|(c, b)| c == "K6BP" && b.addr.is_ipv4() && b.len == 16));
    let out = canonical_hub_list(&l);
    assert_eq!(parse_hub_list(&out).unwrap(), l);
}

fn grants() -> Grants {
    let mut g = Grants::default();
    g.hams_com.insert(p("2001:db8:ab80:1000::/60"));
    g.hub.entry("K6BP".into()).or_default().extend([
        p("2001:db8:ab00:4010::/60"),
        p("2001:db8:ab00:4200::/60"), // outside K6BP's /56
    ]);
    g
}

// Tests [@ANCHOR: hams_net_routing_attach_covered]
// Tests [@ANCHOR: hams_net_routing_grants]
#[test]
fn an_attached_60_needs_a_grant_on_one_of_the_lists() {
    let l = parse_hub_list(HUBS.as_bytes()).unwrap();
    let g = grants();
    // hams.com granted it: any listed hub may carry it
    assert!(attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab80:1000::/60")
    ));
    assert!(attach_covered(
        &l,
        &g,
        "N0CALL",
        &p("2001:db8:ab80:1000::/60")
    ));
    // the hub granted it from its own block
    assert!(attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab00:4010::/60")
    ));
    // a /60 on no list is refused
    assert!(!attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab80:2000::/60")
    ));
    // on the hub's list but outside the hub's own block
    assert!(!attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab00:4200::/60")
    ));
    // inside the block but not on that hub's list (another hub's grant does not count)
    assert!(!attach_covered(
        &l,
        &g,
        "N0CALL",
        &p("2001:db8:ab00:4010::/60")
    ));
    // a hub that is not in the hub list
    assert!(!attach_covered(
        &l,
        &g,
        "W9ZZZ",
        &p("2001:db8:ab80:1000::/60")
    ));
    // a removed grant is dropped
    let mut g2 = g.clone();
    g2.hub
        .get_mut("K6BP")
        .unwrap()
        .remove(&p("2001:db8:ab00:4010::/60"));
    assert!(!attach_covered(
        &l,
        &g2,
        "K6BP",
        &p("2001:db8:ab00:4010::/60")
    ));
}

// Tests [@ANCHOR: hams_net_routing_statement_bytes]
// Tests [@ANCHOR: hams_net_routing_statement_ok]
// Tests [@ANCHOR: hams_net_routing_unhex]
#[test]
fn a_statement_verifies_only_for_its_own_member_hub_and_gen() {
    let sk = SigningKey::from_slice(&[7; 32]).unwrap();
    let m = p("2001:db8:ab80:1000::/60");
    let sig: Signature = sk.sign(&statement_bytes(&m, "K6BP", 3));
    let hex: String = sig
        .to_der()
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let vk = *sk.verifying_key();
    assert!(statement_ok(&vk, &m, "K6BP", 3, &hex));
    assert!(!statement_ok(&vk, &m, "W1AW", 3, &hex));
    assert!(!statement_ok(&vk, &m, "K6BP", 4, &hex));
    assert!(!statement_ok(
        &vk,
        &p("2001:db8:ab80:2000::/60"),
        "K6BP",
        3,
        &hex
    ));
    assert!(!statement_ok(&vk, &m, "K6BP", 3, "zz"));
    assert!(!statement_ok(&vk, &m, "K6BP", 3, "3045"));
}

// Tests [@ANCHOR: hams_net_routing_winning_claim]
// Tests [@ANCHOR: hams_net_routing_claim]
#[test]
fn of_two_hubs_claiming_one_60_the_newer_statement_wins() {
    let c = |hub: &str, nb, gen| Claim {
        hub: hub.into(),
        not_before: nb,
        gen,
    };
    assert!(winning_claim(&[]).is_none());
    let v = [c("K6BP", 100, 5), c("W1AW", 100, 6)];
    assert_eq!(winning_claim(&v).unwrap().hub, "W1AW");
    let v = [c("K6BP", 200, 1), c("W1AW", 100, 9)]; // a newer certificate beats a higher gen
    assert_eq!(winning_claim(&v).unwrap().hub, "K6BP");
    assert!(winning_claim(&[c("K6BP", 100, 5), c("W1AW", 100, 5)]).is_none());
}

// Tests [@ANCHOR: hams_net_routing_grant_list_parse]
// Tests [@ANCHOR: hams_net_routing_grant_list_canonical]
#[test]
fn a_grant_list_round_trips_and_a_bad_line_refuses_it() {
    let src = "hamlink-grants 1\ngrant W1AW 2001:db8:ab80:2000::/60 9\ngrant K6BP 2001:db8:ab80:1000::/60 3\n";
    let g = parse_grant_list(src.as_bytes()).unwrap();
    assert_eq!(g.len(), 2);
    assert_eq!(
        canonical_grant_list(&g),
        b"hamlink-grants 1\ngrant K6BP 2001:db8:ab80:1000::/60 3\ngrant W1AW 2001:db8:ab80:2000::/60 9\n"
    );
    assert!(parse_grant_list(b"hamlink-grants 1\n").unwrap().is_empty());
    for bad in [
        "grant K6BP 2001:db8:ab80:1000::/60 3\n", // no format line
        "hamlink-grants 1\ngrant K6BP 2001:db8:ab80:1000::/56 3\n", // not a /60
        "hamlink-grants 1\ngrant K6BP 2001:db8:ab80:1000::/60\n", // no serial
        "hamlink-grants 1\ngrant K6BP 2001:db8:ab80:1000::/60 03\n", // not plain
        "hamlink-grants 1\ngrant k6bp 2001:db8:ab80:1000::/60 3\n", // lower case
        "hamlink-grants 1\ngrant K6BP 2001:db8:ab80:1000::/60 3 x\n",
        "hamlink-grants 1\ngrant K6BP 2001:db8:ab80:1000::/60 3",
    ] {
        assert!(parse_grant_list(bad.as_bytes()).is_err(), "{bad}");
    }
}

// Tests [@ANCHOR: hams_net_routing_grant_add]
// Tests [@ANCHOR: hams_net_routing_grant_remove]
// Tests [@ANCHOR: hams_net_routing_attach_covered]
#[test]
fn a_hub_grant_covers_until_it_is_removed() {
    let l = parse_hub_list(HUBS.as_bytes()).unwrap();
    let block = p("2001:db8:ab00:4000::/56");
    let m = p("2001:db8:ab00:4030::/60");
    let mut list = std::collections::BTreeSet::new();
    let mut grants = Grants::default();
    // a /60 outside the hub's block is refused at the tool, and by a router even if a bad list held it
    assert!(grant_add(&mut list, &block, "W1AW", &p("2001:db8:ab00:4200::/60")).is_err());
    assert_eq!(grant_add(&mut list, &block, "W1AW", &m), Ok(1));
    assert!(grant_add(&mut list, &block, "N0CALL", &m).is_err());
    grants.hub.insert(
        "K6BP".into(),
        grant_prefixes(&parse_grant_list(&canonical_grant_list(&list)).unwrap()),
    );
    assert!(attach_covered(&l, &grants, "K6BP", &m));
    assert!(
        !attach_covered(&l, &grants, "N0CALL", &m),
        "another hub's block does not cover it"
    );
    // removal is revocation: the next version of the list no longer holds it
    assert!(grant_remove(&mut list, &m));
    assert!(!grant_remove(&mut list, &m));
    grants.hub.insert(
        "K6BP".into(),
        grant_prefixes(&parse_grant_list(&canonical_grant_list(&list)).unwrap()),
    );
    assert!(!attach_covered(&l, &grants, "K6BP", &m));
}

// Tests [@ANCHOR: hams_net_hub_grants_run]
// Tests [@ANCHOR: hams_net_hub_grants_main]
#[test]
fn the_hub_grant_tool_adds_lists_and_removes() {
    let guard = scratch("hubgrants");
    let dir = guard.0.clone();
    let file = dir.join("grants").to_string_lossy().into_owned();
    let run = |a: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_hams_hub_grants"))
            .arg(&file)
            .args(a)
            .output()
            .unwrap()
    };
    let add = run(&[
        "add",
        "--block",
        "2001:db8:ab00:4000::/56",
        "W1AW",
        "2001:db8:ab00:4030::/60",
    ]);
    assert!(add.status.success());
    assert_eq!(
        std::fs::read(&file).unwrap(),
        b"hamlink-grants 1\ngrant W1AW 2001:db8:ab00:4030::/60 1\n"
    );
    let out = run(&[
        "add",
        "--block",
        "2001:db8:ab00:4000::/56",
        "W1AW",
        "2001:db8:ab00:4300::/60",
    ]);
    assert_eq!(out.status.code(), Some(2), "outside the block");
    assert!(String::from_utf8_lossy(&run(&["list"]).stdout).contains("grant W1AW"));
    assert!(run(&["remove", "2001:db8:ab00:4030::/60"]).status.success());
    assert_eq!(std::fs::read(&file).unwrap(), b"hamlink-grants 1\n");
    assert_eq!(
        run(&["remove", "2001:db8:ab00:4030::/60"]).status.code(),
        Some(2)
    );
}

fn hub_signer(k: &SigningKey, serial: u8) -> hams_net_bcast::Signer {
    hub_signer_for(k, serial, "K6BP")
}

fn hub_signer_for(k: &SigningKey, serial: u8, call: &str) -> hams_net_bcast::Signer {
    hams_net_bcast::Signer {
        serial: vec![serial],
        not_before: 1_000,
        not_after: 4_000_000_000,
        public_key: k.verifying_key().to_sec1_point(false).as_bytes().to_vec(),
        callsign: call.into(),
    }
}

// Tests [@ANCHOR: hams_net_routing_sign_grant_list]
// Tests [@ANCHOR: hams_net_routing_accept_hub_grants]
// Tests [@ANCHOR: hams_net_routing_grant_update]
#[test]
fn a_hub_grant_list_is_published_signed_and_a_router_loads_it_only_for_a_listed_hub() {
    let l = parse_hub_list(HUBS.as_bytes()).unwrap();
    let k = SigningKey::from_slice(&[7; 32]).unwrap();
    let s = hub_signer(&k, 1);
    let now = Some(2_000_000_000);
    let mut file = std::collections::BTreeSet::new();
    grant_add(
        &mut file,
        &p("2001:db8:ab00:4000::/56"),
        "W1AW",
        &p("2001:db8:ab00:4010::/60"),
    )
    .unwrap();
    let v1 = canonical_grant_list(&file);
    let mut g = Grants::default();
    let mut seqs = hams_net_bcast::SeqTable::default();
    let m1 = sign_grant_list(&k, [3; 32], "K6BP", 1, 2_000_000_000, &v1);
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m1, &s, now, &mut seqs, None),
        GrantUpdate::Loaded
    );
    assert!(attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab00:4010::/60")
    ));
    // revoking publishes a new list; the removed /60 stops being covered
    assert!(grant_remove(&mut file, &p("2001:db8:ab00:4010::/60")));
    let m2 = sign_grant_list(
        &k,
        [3; 32],
        "K6BP",
        2,
        2_000_000_000,
        &canonical_grant_list(&file),
    );
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m2, &s, now, &mut seqs, None),
        GrantUpdate::Loaded
    );
    assert!(!attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab00:4010::/60")
    ));
    // a replay of the old list is dropped and changes nothing
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m1, &s, now, &mut seqs, None),
        GrantUpdate::Dropped(hams_net_bcast::Reject::Replay)
    );
}

// Tests [@ANCHOR: hams_net_routing_accept_hub_grants]
#[test]
fn a_valid_certificate_of_another_callsign_cannot_publish_a_hubs_grant_list() {
    let l = parse_hub_list(HUBS.as_bytes()).unwrap();
    let k = SigningKey::from_slice(&[7; 32]).unwrap();
    let list = b"hamlink-grants 1\ngrant W1AW 2001:db8:ab00:4010::/60 1\n";
    let mut g = Grants::default();
    let mut seqs = hams_net_bcast::SeqTable::default();
    let m = sign_grant_list(&k, [3; 32], "K6BP", 1, 2_000_000_000, list);
    let other = hub_signer_for(&k, 1, "W1AW");
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m, &other, Some(2_000_000_000), &mut seqs, None),
        GrantUpdate::NotAHubChannel
    );
}

// Tests [@ANCHOR: hams_net_routing_accept_hub_grants]
#[test]
fn a_grant_message_from_a_callsign_that_is_not_a_hub_or_with_a_wrong_key_or_list_is_refused() {
    let l = parse_hub_list(HUBS.as_bytes()).unwrap();
    let k = SigningKey::from_slice(&[7; 32]).unwrap();
    let other = SigningKey::from_slice(&[8; 32]).unwrap();
    let s = hub_signer(&k, 1);
    let now = Some(2_000_000_000);
    let list = b"hamlink-grants 1\ngrant W1AW 2001:db8:ab00:4010::/60 1\n";
    let mut g = Grants::default();
    let mut seqs = hams_net_bcast::SeqTable::default();
    // KB1XYZ is not in the hub list
    let m = sign_grant_list(&k, [3; 32], "KB1XYZ", 1, 2_000_000_000, list);
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m, &s, now, &mut seqs, None),
        GrantUpdate::NotAHubChannel
    );
    // another channel name, and a channel not under the publisher's own callsign
    let mut m = sign_grant_list(&k, [3; 32], "K6BP", 1, 2_000_000_000, list);
    m.name = "hosts".into();
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m, &s, now, &mut seqs, None),
        GrantUpdate::NotAHubChannel
    );
    let mut m = sign_grant_list(&k, [3; 32], "K6BP", 1, 2_000_000_000, list);
    m.pub_call = "N0CALL".into();
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m, &s, now, &mut seqs, None),
        GrantUpdate::NotAHubChannel
    );
    // signed with a key that is not the certificate's
    let m = sign_grant_list(&other, [3; 32], "K6BP", 1, 2_000_000_000, list);
    assert_eq!(
        accept_hub_grants(&l, &mut g, &m, &s, now, &mut seqs, None),
        GrantUpdate::Dropped(hams_net_bcast::Reject::BadSignature)
    );
    // a signed but unparsable list leaves the last good one
    let good = sign_grant_list(&k, [3; 32], "K6BP", 1, 2_000_000_000, list);
    assert_eq!(
        accept_hub_grants(&l, &mut g, &good, &s, now, &mut seqs, None),
        GrantUpdate::Loaded
    );
    let bad = sign_grant_list(
        &k,
        [3; 32],
        "K6BP",
        2,
        2_000_000_000,
        b"hamlink-grants 1\nrubbish\n",
    );
    assert_eq!(
        accept_hub_grants(&l, &mut g, &bad, &s, now, &mut seqs, None),
        GrantUpdate::BadList
    );
    assert!(attach_covered(
        &l,
        &g,
        "K6BP",
        &p("2001:db8:ab00:4010::/60")
    ));
    // a head (empty payload) asks for the whole file
    let mut head = sign_grant_list(&k, [3; 32], "K6BP", 3, 2_000_000_000, list);
    head.payload.clear();
    let head = {
        use p256::ecdsa::signature::Signer as _;
        let mut h = head;
        let sig: Signature = k.sign(&hams_net_bcast::signing_bytes(&h));
        h.signature = sig.to_der().as_bytes().to_vec();
        h
    };
    assert_eq!(
        accept_hub_grants(&l, &mut g, &head, &s, now, &mut seqs, None),
        GrantUpdate::Fetch
    );
}

// Tests [@ANCHOR: hams_net_hub_grants_http]
// Tests [@ANCHOR: hams_net_hub_grants_publish]
// Tests [@ANCHOR: hams_net_routing_sign_grant_head]
// Tests [@ANCHOR: hams_net_routing_sign_grant]
#[test]
fn the_hub_grant_tool_publishes_the_signed_list_with_the_next_seq_to_the_servers_post() {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};
    let guard = scratch("hubpublish");
    let dir = guard.0.clone();
    let k = SigningKey::from_slice(&[7; 32]).unwrap();
    let key = dir.join("key.pem");
    {
        use p256::pkcs8::EncodePrivateKey;
        std::fs::write(&key, k.to_pkcs8_pem(Default::default()).unwrap().as_bytes()).unwrap();
    }
    let der = b"leaf certificate bytes";
    let chain = dir.join("chain.pem");
    {
        use base64::Engine;
        let b = base64::engine::general_purpose::STANDARD.encode(der);
        std::fs::write(
            &chain,
            format!("-----BEGIN CERTIFICATE-----\n{b}\n-----END CERTIFICATE-----\n"),
        )
        .unwrap();
    }
    let file = dir.join("grants");
    let run = |a: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_hams_hub_grants"))
            .arg(&file)
            .args(a)
            .output()
            .unwrap()
    };
    assert!(run(&[
        "add",
        "--block",
        "2001:db8:ab00:4000::/56",
        "W1AW",
        "2001:db8:ab00:4030::/60"
    ])
    .status
    .success());

    // a fake www.ham: GET head answers the held head (404 when none), POST stores the body
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let posted: Arc<Mutex<Vec<String>>> = Arc::default();
    let head: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    let (p2, h2) = (posted.clone(), head.clone());
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let mut c = c.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (at, want) = loop {
                let n = c.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let h = String::from_utf8_lossy(&buf[..at]).to_lowercase();
                    let len = h
                        .split("content-length: ")
                        .nth(1)
                        .and_then(|r| r.split("\r\n").next())
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if buf.len() >= at + 4 + len {
                        break (at, len);
                    }
                }
            };
            let line = String::from_utf8_lossy(&buf[..at])
                .lines()
                .next()
                .unwrap()
                .to_string();
            let body = String::from_utf8_lossy(&buf[at + 4..at + 4 + want]).into_owned();
            let reply: Vec<u8> = if line.starts_with("GET ") && line.ends_with("/head HTTP/1.0") {
                match &*h2.lock().unwrap() {
                    Some(h) => [b"HTTP/1.0 200 OK\r\n\r\n".as_slice(), h].concat(),
                    None => b"HTTP/1.0 404 Not Found\r\n\r\nno\n".to_vec(),
                }
            } else {
                p2.lock().unwrap().push(format!("{line}\n{body}"));
                b"HTTP/1.0 201 Created\r\n\r\nstored\n".to_vec()
            };
            c.write_all(&reply).unwrap();
        }
    });
    let publish = || {
        run(&[
            "publish",
            "--call",
            "K6BP",
            "--key",
            key.to_str().unwrap(),
            "--chain",
            chain.to_str().unwrap(),
            "--server",
            &addr,
        ])
    };
    let check = |post: &str, seq: u64| {
        use base64::Engine;
        let (line, json) = post.split_once('\n').unwrap();
        let id: String = hams_net_bcast::channel_id("K6BP", "hamlink-grants")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(line, format!("POST /bcast/{id} HTTP/1.0"));
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD;
        let m = hams_net_bcast::decode(&b64.decode(v["head"].as_str().unwrap()).unwrap()).unwrap();
        let data = b64.decode(v["file"].as_str().unwrap()).unwrap();
        assert_eq!(
            data,
            b"hamlink-grants 1\ngrant W1AW 2001:db8:ab00:4030::/60 1\n"
        );
        assert!(v["chain_pem"]
            .as_str()
            .unwrap()
            .starts_with("-----BEGIN CERTIFICATE-----\n"));
        assert_eq!(
            (m.seq, m.pub_call.as_str(), m.cert_fingerprint),
            (seq, "K6BP", hams_net_bcast::sha256(der))
        );
        assert!(m.payload.is_empty() && hams_net_bcast::file_matches(&data, &m.file_sha256));
        hams_net_bcast::verify_envelope(&m, &hub_signer(&k, 1), Some(m.issued_at)).unwrap();
        m
    };
    let first = publish();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let m = check(&posted.lock().unwrap()[0], 1);
    *head.lock().unwrap() = Some(hams_net_bcast::encode(&m));
    assert!(publish().status.success());
    check(&posted.lock().unwrap()[1], 2);
    // a chain file with Windows line ends still posts valid JSON (a raw CR in a JSON string is not)
    {
        use base64::Engine;
        let b = base64::engine::general_purpose::STANDARD.encode(der);
        std::fs::write(
            &chain,
            format!("-----BEGIN CERTIFICATE-----\r\n{b}\r\n-----END CERTIFICATE-----\r\n"),
        )
        .unwrap();
    }
    assert!(publish().status.success());
    check(&posted.lock().unwrap()[2], 2);
    // a missing list is refused rather than published empty
    let _ = std::fs::remove_file(&file);
    assert!(!publish().status.success());
}

// Tests [@ANCHOR: hams_net_routing_present_chain]
#[test]
fn a_whole_file_message_carries_the_chain_and_a_head_does_not() {
    let k = SigningKey::from_slice(&[7; 32]).unwrap();
    let list = b"hamlink-grants 1\n";
    let chain = vec![vec![1u8; 10], vec![2u8; 10]];
    let whole = present_chain(
        sign_grant_list(
            &k,
            hams_net_bcast::sha256(&chain[0]),
            "K6BP",
            1,
            2_000_000_000,
            list,
        ),
        chain.clone(),
    );
    assert_eq!(whole.chain, chain);
    assert_eq!(
        hams_net_bcast::decode(&hams_net_bcast::encode(&whole))
            .unwrap()
            .chain,
        chain
    );
    let head = present_chain(
        sign_grant_head(
            &k,
            hams_net_bcast::sha256(&chain[0]),
            "K6BP",
            1,
            2_000_000_000,
            list,
        ),
        chain,
    );
    assert!(head.chain.is_empty());
}

// Tests [@ANCHOR: hams_net_routing_attach]
#[test]
fn an_attach_line_may_carry_the_member_certificate_chain() {
    let src = format!("attach 2001:db8:ab80:1000::/60 7:3045ab {FP} 3082aa,3082bb\n");
    let f = parse(src.as_bytes()).unwrap();
    let a = f.attaches.iter().next().unwrap();
    assert_eq!(
        a.chain,
        vec![vec![0x30, 0x82, 0xaa], vec![0x30, 0x82, 0xbb]]
    );
    assert_eq!(canonical(&f), src.as_bytes());
    for bad in [
        format!("attach 2001:db8:ab80:1000::/60 7:3045ab {FP} zz\n"),
        format!("attach 2001:db8:ab80:1000::/60 7:3045ab {FP} 30,30,30,30,30\n"),
        format!("attach 2001:db8:ab80:1000::/60 7:3045ab {FP} 30,\n"),
    ] {
        assert!(parse(bad.as_bytes()).is_err(), "{bad}");
    }
}
