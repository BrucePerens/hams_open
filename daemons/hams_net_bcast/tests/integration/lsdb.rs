#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The link-state database: paths, the entitlement checks, hub withdrawal, and the install step with a fake kernel table.
use hams_net_bcast::lsdb::*;
use hams_net_bcast::routing::*;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use std::collections::{BTreeMap, BTreeSet};

fn p(s: &str) -> Prefix {
    Prefix::parse(s).unwrap()
}

const A: &str = "AAA1";
const B: &str = "BBB1";
const C: &str = "CCC1";
const D: &str = "DDD1";

fn block(call: &str) -> Prefix {
    p(match call {
        A => "2001:db8:100::/56",
        B => "2001:db8:200::/56",
        C => "2001:db8:300::/56",
        _ => "2001:db8:400::/56",
    })
}

fn hub_list(calls: &[&str]) -> HubList {
    let mut t = String::from("hamlink-hubs 1\n");
    for c in calls {
        t += &format!("hub {c} {}\n", block(c));
    }
    parse_hub_list(t.as_bytes()).unwrap()
}

fn db(files: &[(&str, &str)], hubs: &[&str]) -> Lsdb {
    let mut d = Lsdb::default();
    d.set_hub_list(hub_list(hubs));
    for (c, f) in files {
        d.set_file(c, f.as_bytes()).unwrap();
    }
    d
}

fn no_keys(_: &str, _: &[Vec<u8>]) -> Option<MemberKey> {
    None
}

fn routes(d: &Lsdb, me: &str) -> BTreeMap<String, (String, u32)> {
    d.compute(me, &BTreeSet::new(), &no_keys)
        .into_iter()
        .map(|r| (r.hub, (r.next_hop, r.cost)))
        .collect()
}

// Tests [@ANCHOR: hams_net_lsdb]
// Tests [@ANCHOR: hams_net_lsdb_set_hub_list]
// Tests [@ANCHOR: hams_net_lsdb_set_file]
// Tests [@ANCHOR: hams_net_lsdb_remove_file]
// Tests [@ANCHOR: hams_net_lsdb_usable]
// Tests [@ANCHOR: hams_net_lsdb_paths]
// Tests [@ANCHOR: hams_net_lsdb_compute]
// Tests [@ANCHOR: hams_net_lsdb_route]
#[test]
fn rf_at_10_beats_a_tunnel_at_100_and_the_tunnel_is_the_backup() {
    // A-B by rf and tunnel, B-C by rf, A-C by tunnel only.
    let files = [
        (
            A,
            "link BBB1 rf 10\nlink BBB1 tunnel 100\nlink CCC1 tunnel 100\n",
        ),
        (
            B,
            "link AAA1 rf 10\nlink AAA1 tunnel 100\nlink CCC1 rf 10\n",
        ),
        (C, "link AAA1 tunnel 100\nlink BBB1 rf 10\n"),
    ];
    let mut d = db(&files, &[A, B, C]);
    let r = routes(&d, A);
    assert_eq!(r[B], (B.to_string(), 10), "the rf link of the pair is used");
    assert_eq!(
        r[C],
        (B.to_string(), 20),
        "rf twice beats the direct tunnel"
    );
    assert!(!r.contains_key(A), "own block is local");
    // B's rf to C fails and B republishes without it: C is reached by the tunnel.
    d.set_file(B, b"link AAA1 rf 10\nlink AAA1 tunnel 100\n")
        .unwrap();
    let r = routes(&d, A);
    assert_eq!(r[C], (C.to_string(), 100));
    assert!(
        d.set_file(B, b"link AAA1 rf 10").is_err(),
        "bad file refused"
    );
    assert_eq!(routes(&d, A)[C].1, 100, "the last good file stays");
}

#[test]
fn a_one_way_link_is_not_used() {
    let d = db(
        &[
            (A, "link BBB1 rf 10\n"),
            (B, "link CCC1 rf 10\n"),
            (C, "link BBB1 rf 10\n"),
        ],
        &[A, B, C],
    );
    let r = routes(&d, A);
    assert!(r.is_empty(), "A lists B but B does not list A: {r:?}");
}

#[test]
fn a_hub_not_in_the_list_is_ignored_and_a_withdrawn_hub_goes() {
    let files = [
        (A, "link BBB1 rf 10\nlink DDD1 rf 10\n"),
        (B, "link AAA1 rf 10\nlink CCC1 rf 10\n"),
        (C, "link BBB1 rf 10\n"),
        (D, "link AAA1 rf 10\n"),
    ];
    let mut d = db(&files, &[A, B, C]);
    assert!(
        !routes(&d, A).contains_key(D),
        "D is well linked but not listed"
    );
    d.set_hub_list(hub_list(&[A, B, D]));
    let r = routes(&d, A);
    assert!(
        r.contains_key(D) && !r.contains_key(C),
        "C is withdrawn with its files: {r:?}"
    );
    assert!(d.set_file(C, b"").is_ok());
    assert!(
        !routes(&d, A).contains_key(C),
        "a file of an unlisted hub changes nothing"
    );
}

// Tests [@ANCHOR: hams_net_lsdb_set_deprecated]
#[test]
fn a_deprecated_hub_drops_with_its_links() {
    let files = [
        (A, "link BBB1 rf 10\n"),
        (B, "link AAA1 rf 10\nlink CCC1 rf 10\n"),
        (C, "link BBB1 rf 10\n"),
    ];
    let mut d = db(&files, &[A, B, C]);
    d.set_deprecated(BTreeSet::new(), [B.to_string()].into());
    assert!(routes(&d, A).is_empty(), "C is only reached through B");
}

fn grants(hams: &[&str], hub: &[(&str, &[&str])]) -> Grants {
    Grants {
        hams_com: hams.iter().map(|s| p(s)).collect(),
        hub: hub
            .iter()
            .map(|(h, v)| (h.to_string(), v.iter().map(|s| p(s)).collect()))
            .collect(),
        owners: hams.iter().map(|s| (p(s), OWNER.to_string())).collect(),
    }
}

// Tests [@ANCHOR: hams_net_lsdb_set_grants]
// Tests [@ANCHOR: hams_net_lsdb_attachments]
#[test]
fn attachments_need_a_grant_and_a_hub_block_that_covers_it_and_respect_the_deprecation_list() {
    let m_hub = "2001:db8:200:10::/60"; // inside B's block, granted by B
    let m_other = "2001:db8:200:20::/60"; // inside B's block, never granted
    let m_hams = "2001:db8:ff00:10::/60"; // outside every block, granted by hams.com
    let m_foreign = "2001:db8:300:30::/60"; // in C's block but B claims it and B granted it
    let files = [
        (A, "link BBB1 rf 10\n"),
        (
            B,
            "link AAA1 rf 10\nattach 2001:db8:200:10::/60\nattach 2001:db8:200:20::/60\nattach 2001:db8:ff00:10::/60\nattach 2001:db8:300:30::/60\n",
        ),
    ];
    let mut d = db(&files, &[A, B, C]);
    let all: BTreeSet<Prefix> = [m_hub, m_other, m_hams, m_foreign]
        .iter()
        .map(|s| p(s))
        .collect();
    let got = |d: &Lsdb| -> BTreeSet<String> {
        d.compute(A, &all, &no_keys)
            .into_iter()
            .filter(|r| r.prefix.len == 60)
            .map(|r| r.prefix.to_string())
            .collect()
    };
    assert!(got(&d).is_empty(), "no grant lists loaded yet");
    d.set_grants(grants(&[m_hams], &[(B, &[m_hub, m_foreign])]));
    // m_hub is inside B's /56 and takes the same path as the block, so it needs no route of its own; the others do.
    let g = got(&d);
    assert_eq!(g, ["2001:db8:ff00:10::/60".to_string()].into(), "{g:?}");
    // interest policy: only wanted /60s are installed.
    let one: BTreeSet<Prefix> = [p(m_hams)].into();
    assert!(d
        .compute(A, &BTreeSet::new(), &no_keys)
        .iter()
        .all(|r| r.prefix.len == 56));
    assert_eq!(d.compute(A, &one, &no_keys).len(), 2);
    // released: on the deprecation list, dropped at once.
    d.set_deprecated(one, BTreeSet::new());
    assert!(got(&d).is_empty());
}

struct Member {
    sk: SigningKey,
    not_before: u64,
}

impl Member {
    fn attach(&self, m: &Prefix, hub: &str, gen: u64) -> String {
        let sig: Signature = self.sk.sign(&statement_bytes(m, hub, gen));
        let hex: String = sig
            .to_der()
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("attach {m} {gen}:{hex} {}\n", "ab".repeat(32))
    }
}

/// The callsign the hams.com grant list names for the test /60, and the one the certificates below carry.
const OWNER: &str = "KJ6OWN";

fn keys_of(
    ms: Vec<(&'static str, VerifyingKey, u64)>,
) -> impl Fn(&str, &[Vec<u8>]) -> Option<MemberKey> {
    keys_of_call(ms, OWNER)
}

fn keys_of_call(
    ms: Vec<(&'static str, VerifyingKey, u64)>,
    call: &'static str,
) -> impl Fn(&str, &[Vec<u8>]) -> Option<MemberKey> {
    move |fp, _| {
        ms.iter()
            .find(|(f, _, _)| fp.starts_with(f))
            .map(|(_, k, nb)| (*k, *nb, call.to_string()))
    }
}

// Tests [@ANCHOR: hams_net_lsdb_member_key]
#[test]
fn two_hubs_claiming_one_60_the_higher_signed_statement_wins_and_a_tie_or_no_statement_refuses_both(
) {
    let m60 = p("2001:db8:ff00:10::/60");
    let sk = SigningKey::from_slice(&[5; 32]).unwrap();
    let me = Member {
        sk: sk.clone(),
        not_before: 100,
    };
    let keys = keys_of(vec![("abab", *sk.verifying_key(), me.not_before)]);
    let files = |b: String, c: String| {
        [
            (A, "link BBB1 rf 10\nlink CCC1 rf 10\n".to_string()),
            (B, format!("link AAA1 rf 10\n{b}")),
            (C, format!("link AAA1 rf 10\n{c}")),
        ]
    };
    let build = |b: String, c: String| {
        let f = files(b, c);
        let mut d = Lsdb::default();
        d.set_hub_list(hub_list(&[A, B, C]));
        for (h, t) in &f {
            d.set_file(h, t.as_bytes()).unwrap();
        }
        d.set_grants(grants(&["2001:db8:ff00:10::/60"], &[]));
        d
    };
    let interest: BTreeSet<Prefix> = [m60].into();
    let owner = |d: &Lsdb, k: &KeyFn<'_>| {
        d.compute(A, &interest, k)
            .into_iter()
            .find(|r| r.prefix == m60)
            .map(|r| r.hub)
    };
    let d = build(me.attach(&m60, B, 1), me.attach(&m60, C, 2));
    assert_eq!(owner(&d, &keys).as_deref(), Some(C), "gen 2 beats gen 1");
    let d = build(me.attach(&m60, B, 2), me.attach(&m60, C, 2));
    assert_eq!(owner(&d, &keys), None, "equal claims: both refused");
    let d = build(format!("attach {m60}\n"), format!("attach {m60}\n"));
    assert_eq!(owner(&d, &keys), None, "no statements: both refused");
    let d = build(format!("attach {m60}\n"), me.attach(&m60, C, 1));
    assert_eq!(
        owner(&d, &keys).as_deref(),
        Some(C),
        "a statement beats none"
    );
    let d = build(me.attach(&m60, C, 1), me.attach(&m60, C, 1));
    assert_eq!(
        owner(&d, &keys).as_deref(),
        Some(C),
        "B's statement names C, so it does not count"
    );
    let d = build(format!("attach {m60}\n"), String::new());
    assert_eq!(
        owner(&d, &keys).as_deref(),
        Some(B),
        "a lone claim needs no statement"
    );
}

// Tests [@ANCHOR: hams_net_lsdb_attachments]
#[test]
fn a_statement_counts_only_when_its_certificate_is_the_grantees() {
    let m60 = p("2001:db8:ff00:10::/60");
    let sk = SigningKey::from_slice(&[5; 32]).unwrap();
    let me = Member {
        sk: sk.clone(),
        not_before: 100,
    };
    let build = |b: String, c: String| {
        let mut d = Lsdb::default();
        d.set_hub_list(hub_list(&[A, B, C]));
        for (h, t) in [
            (A, "link BBB1 rf 10\nlink CCC1 rf 10\n".to_string()),
            (B, format!("link AAA1 rf 10\n{b}")),
            (C, format!("link AAA1 rf 10\n{c}")),
        ] {
            d.set_file(h, t.as_bytes()).unwrap();
        }
        d.set_grants(grants(&["2001:db8:ff00:10::/60"], &[]));
        d
    };
    let interest: BTreeSet<Prefix> = [m60].into();
    let owner = |d: &Lsdb, k: &KeyFn<'_>| {
        d.compute(A, &interest, k)
            .into_iter()
            .find(|r| r.prefix == m60)
            .map(|r| r.hub)
    };
    // B has the statement of the grantee, C one signed by another member's valid certificate (a hub operator's, say) for the same /60.
    let d = build(me.attach(&m60, B, 1), me.attach(&m60, C, 9));
    let own = keys_of(vec![("abab", *sk.verifying_key(), me.not_before)]);
    assert_eq!(
        owner(&d, &own).as_deref(),
        Some(C),
        "the grantee's cert counts"
    );
    let other = keys_of_call(vec![("abab", *sk.verifying_key(), me.not_before)], "N0CALL");
    assert_eq!(
        owner(&d, &other),
        None,
        "a certificate of another callsign signs no statement for this /60: neither claim is valid"
    );
}

#[derive(Default)]
struct Fake {
    table: BTreeMap<Prefix, String>,
    fail: bool,
    log: Vec<String>,
}

impl Installer for Fake {
    fn install(&mut self, r: &Route) -> Result<(), String> {
        if self.fail {
            return Err("busy".into());
        }
        self.log.push(format!("add {}", r.prefix));
        self.table.insert(r.prefix, r.next_hop.clone());
        Ok(())
    }
    fn remove(&mut self, prefix: &Prefix) -> Result<(), String> {
        if self.fail {
            return Err("busy".into());
        }
        self.log.push(format!("del {prefix}"));
        self.table.remove(prefix);
        Ok(())
    }
}

fn route(prefix: &str, via: &str) -> Route {
    Route {
        prefix: p(prefix),
        hub: via.into(),
        next_hop: via.into(),
        cost: 10,
    }
}

// Tests [@ANCHOR: hams_net_lsdb_installer]
// Tests [@ANCHOR: hams_net_lsdb_reconcile]
#[test]
fn reconcile_adds_changes_removes_and_retries_a_failure() {
    let (mut inst, mut fake) = (BTreeMap::new(), Fake::default());
    let w1 = [route("2001:db8:200::/56", B), route("2001:db8:300::/56", C)];
    assert!(reconcile(&mut inst, &w1, &mut fake).is_empty());
    assert_eq!(fake.table.len(), 2);
    // unchanged: no kernel calls
    reconcile(&mut inst, &w1, &mut fake);
    assert_eq!(fake.log.len(), 2);
    // C moves behind B, B's block goes
    let w2 = [route("2001:db8:300::/56", B)];
    fake.fail = true;
    let errs = reconcile(&mut inst, &w2, &mut fake);
    assert_eq!(errs.len(), 2, "{errs:?}");
    fake.fail = false;
    assert!(reconcile(&mut inst, &w2, &mut fake).is_empty());
    assert_eq!(fake.table, [(p("2001:db8:300::/56"), B.to_string())].into());
    assert_eq!(inst.len(), 1);
}

// Tests [@ANCHOR: hams_net_lsdb_attachments]
#[test]
fn the_certificate_chain_on_an_attach_line_reaches_the_resolver() {
    let m60 = p("2001:db8:ff00:10::/60");
    let sk = SigningKey::from_slice(&[5; 32]).unwrap();
    let me = Member {
        sk: sk.clone(),
        not_before: 100,
    };
    let (b, c) = (me.attach(&m60, B, 1), me.attach(&m60, C, 2));
    let (b, c) = (
        b.trim_end().to_string() + " 3082aa\n",
        c.trim_end().to_string() + " 3082aa\n",
    );
    let mut d = Lsdb::default();
    d.set_hub_list(hub_list(&[A, B, C]));
    for (h, t) in [
        (A, "link BBB1 rf 10\nlink CCC1 rf 10\n".to_string()),
        (B, format!("link AAA1 rf 10\n{b}")),
        (C, format!("link AAA1 rf 10\n{c}")),
    ] {
        d.set_file(h, t.as_bytes()).unwrap();
    }
    d.set_grants(grants(&["2001:db8:ff00:10::/60"], &[]));
    // a resolver that knows the key only from the presented chain, like a node that saw no message from the member
    let k = *sk.verifying_key();
    let resolver = move |_: &str, chain: &[Vec<u8>]| {
        (chain == [vec![0x30, 0x82, 0xaa]]).then(|| (k, 100, OWNER.to_string()))
    };
    let interest: BTreeSet<Prefix> = [m60].into();
    let owner = d
        .compute(A, &interest, &resolver)
        .into_iter()
        .find(|r| r.prefix == m60)
        .map(|r| r.hub);
    assert_eq!(owner.as_deref(), Some(C), "gen 2 beats gen 1");
}

const E: &str = "EEE1";

fn club(member: &str) -> (HubList, Grants) {
    let list = parse_hub_list(b"hamlink-hubs 1\nhub EEE1 2001:db8:500::/56\n").unwrap();
    let grants = Grants {
        hams_com: [p(member)].into(),
        hub: BTreeMap::new(),
        owners: [(p(member), OWNER.to_string())].into(),
    };
    (list, grants)
}

fn delegation(
    issuer: &str,
    proof: hams_net_bcast::delegation::Proof,
) -> hams_net_bcast::delegation::Delegation {
    hams_net_bcast::delegation::Delegation {
        prefix: p("2001:db8:500::/40"),
        issuer: issuer.to_string(),
        proof,
    }
}

// Tests [@ANCHOR: hams_net_lsdb_set_issuer]
// Tests [@ANCHOR: hams_net_lsdb_set_delegations]
// Tests [@ANCHOR: hams_net_lsdb_hub_entries]
#[test]
fn a_second_issuers_hub_and_member_route_beside_hams_coms_only_inside_its_delegation() {
    use hams_net_bcast::delegation::Proof;
    let m = "2001:db8:5ff:10::/60"; // inside the club's delegated /40, outside its hub block
    let files = [
        (A, "link BBB1 rf 10\n"),
        (B, "link AAA1 rf 10\nlink EEE1 rf 10\n"),
        (E, "link BBB1 rf 10\nattach 2001:db8:5ff:10::/60\n"),
    ];
    let mut d = db(&files[..2], &[A, B]);
    d.set_file(E, files[2].1.as_bytes()).unwrap();
    let (list, grants) = club(m);
    d.set_issuer("club", list, grants);
    let want: BTreeSet<Prefix> = [p(m)].into();
    let routed = |d: &Lsdb| -> Vec<(String, String)> {
        d.compute(A, &want, &no_keys)
            .into_iter()
            .map(|r| (r.prefix.to_string(), r.hub))
            .collect()
    };
    let hams_only = vec![("2001:db8:200::/56".to_string(), B.to_string())];
    assert_eq!(
        routed(&d),
        hams_only,
        "no delegation: the club's hub and member are ignored"
    );
    assert_eq!(d.hub_calls(), vec![A.to_string(), B.to_string()]);

    d.set_delegations(vec![delegation("club", Proof::Anchor)]);
    let both = vec![
        ("2001:db8:200::/56".to_string(), B.to_string()),
        ("2001:db8:500::/56".to_string(), E.to_string()),
        (m.to_string(), E.to_string()),
    ];
    assert_eq!(
        routed(&d),
        both,
        "hams.com's hub and the club's route side by side"
    );
    assert!(d.hub_calls().contains(&E.to_string()));

    // another issuer with an equal claim over the same block: refused for both, never picked.
    d.set_delegations(vec![
        delegation("club", Proof::Anchor),
        delegation("other", Proof::Anchor),
    ]);
    assert_eq!(routed(&d), hams_only);
    // an RPKI-proven delegation beats the anchor approval of the other issuer.
    d.set_delegations(vec![
        delegation("club", Proof::Rpki { depth: 1 }),
        delegation("other", Proof::Anchor),
    ]);
    assert_eq!(routed(&d), both);
    // the delegation names another issuer: the club has nothing.
    d.set_delegations(vec![delegation("other", Proof::Anchor)]);
    assert_eq!(routed(&d), hams_only);
}

// Tests [@ANCHOR: hams_net_lsdb_compute]
#[test]
fn a_delegated_ipv4_hub_block_is_routed_as_an_ipv4_prefix_through_a_neighbour() {
    use hams_net_bcast::delegation::{Delegation, Proof};
    let mut d = db(
        &[
            (A, "link BBB1 rf 10\n"),
            (B, "link AAA1 rf 10\nlink EEE1 rf 10\n"),
        ],
        &[A, B],
    );
    d.set_file(E, b"link BBB1 rf 10\n").unwrap();
    let list = parse_hub_list(b"hamlink-hubs 1\nhub EEE1 44.1.0.0/16\n").unwrap();
    d.set_issuer("ardc", list, Grants::default());
    d.set_delegations(vec![Delegation {
        prefix: p("44.0.0.0/9"),
        issuer: "ardc".into(),
        proof: Proof::Anchor,
    }]);
    let r: Vec<_> = d
        .compute(A, &BTreeSet::new(), &no_keys)
        .into_iter()
        .filter(|r| r.prefix.addr.is_ipv4())
        .collect();
    assert_eq!(r.len(), 1);
    assert_eq!(
        (
            r[0].prefix.to_string(),
            r[0].hub.as_str(),
            r[0].next_hop.as_str(),
            r[0].cost
        ),
        ("44.1.0.0/16".to_string(), E, B, 20)
    );
}
