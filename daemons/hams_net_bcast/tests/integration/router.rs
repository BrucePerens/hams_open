#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Three hubs flooding to each other with fake neighbours and fake kernel tables: files and lists in, routes out, a failed link
//! rerouted within one flood; liveness and the file a hub publishes about its own links.
use hams_net_bcast::flood::*;
use hams_net_bcast::lsdb::*;
use hams_net_bcast::router::*;
use hams_net_bcast::routing::*;
use hams_net_bcast::*;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const HUBS: [&str; 3] = ["AAA1", "BBB1", "CCC1"];
const LIST: &str = "hamlink-hubs 1\nhub AAA1 2001:db8:100::/56\nhub BBB1 2001:db8:200::/56\nhub CCC1 2001:db8:300::/56\n";

fn key() -> SigningKey {
    SigningKey::from_slice(&[7; 32]).unwrap()
}

fn resolve(_: &Message) -> Option<Signer> {
    Some(Signer {
        serial: vec![1],
        not_before: 0,
        not_after: u64::MAX,
        public_key: key()
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec(),
        callsign: String::new(),
    })
}

fn no_keys(_: &str, _: &[Vec<u8>]) -> Option<MemberKey> {
    None
}

fn patch(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut c = zstd::bulk::Compressor::with_dictionary(19, old).unwrap();
    c.long_distance_matching(true).unwrap();
    c.window_log(23).unwrap();
    c.compress(new).unwrap()
}

fn msg(ns: &str, name: &str, seq: u64, old: Option<&[u8]>, file: &[u8]) -> Message {
    let (format, payload) = match old {
        Some(o) => (FORMAT_ZSTD, patch(o, file)),
        None => (FORMAT_WHOLE, file.to_vec()),
    };
    let mut m = Message {
        channel: channel_id(ns, name),
        namespace: ns.into(),
        name: name.into(),
        seq,
        issued_at: 1,
        pub_call: ns.into(),
        file_sha256: sha256(file),
        delta_format: format,
        cert_fingerprint: [9; 32],
        payload,
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

#[derive(Default)]
struct Fake {
    table: BTreeMap<Prefix, String>,
}

impl Installer for Fake {
    fn install(&mut self, r: &Route) -> Result<(), String> {
        self.table.insert(r.prefix, r.next_hop.clone());
        Ok(())
    }
    fn remove(&mut self, prefix: &Prefix) -> Result<(), String> {
        self.table.remove(prefix);
        Ok(())
    }
}

/// Routers 0..3 are AAA1, BBB1, CCC1; the peer id of a neighbour is its index.
struct Net {
    r: Vec<Router<Fake>>,
    q: VecDeque<(usize, Peer, Wire)>,
}

impl Net {
    fn new() -> Net {
        let list = parse_hub_list(LIST.as_bytes()).unwrap();
        let mut n = Net {
            r: HUBS
                .iter()
                .map(|h| Router::new(h, list.clone(), Fake::default()))
                .collect(),
            q: VecDeque::new(),
        };
        for a in 0..3 {
            for b in 0..3 {
                if a != b {
                    let outs = n.r[a].add_peer(b as Peer);
                    n.send(a, outs);
                }
            }
        }
        n.run();
        n
    }
    fn send(&mut self, from: usize, outs: Vec<Out>) {
        for o in outs {
            self.q.push_back((o.to as usize, from as Peer, o.wire));
        }
    }
    fn run(&mut self) {
        while let Some((to, from, w)) = self.q.pop_front() {
            let outs = self.r[to].handle(from, w, &resolve, &no_keys, 1000);
            self.send(to, outs);
        }
    }
    fn publish(&mut self, at: usize, m: Message) {
        let outs = self.r[at].handle(LOCAL, Wire::Push(m), &resolve, &no_keys, 1000);
        self.send(at, outs);
        self.run();
    }
    fn table(&self, n: usize) -> BTreeMap<String, String> {
        self.r[n]
            .installer()
            .table
            .iter()
            .map(|(p, v)| (p.to_string(), v.clone()))
            .collect()
    }
}

const A_FILE: &[u8] = b"hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\nlink CCC1 tunnel 100\n";
const B_FILE: &[u8] = b"hub BBB1 2001:db8:200::/56\nlink AAA1 rf 10\nlink CCC1 rf 10\n";
const C_FILE: &[u8] = b"hub CCC1 2001:db8:300::/56\nlink AAA1 tunnel 100\nlink BBB1 rf 10\n";

// Tests [@ANCHOR: hams_net_router]
// Tests [@ANCHOR: hams_net_router_new]
// Tests [@ANCHOR: hams_net_router_handle]
// Tests [@ANCHOR: hams_net_router_tick]
// Tests [@ANCHOR: hams_net_router_refresh]
// Tests [@ANCHOR: hams_net_router_changed]
// Tests [@ANCHOR: hams_net_router_add_peer]
// Tests [@ANCHOR: hams_net_router_use_hub_list]
#[test]
fn three_hubs_converge_and_a_failed_link_reroutes_within_one_flood() {
    let mut n = Net::new();
    for (i, f) in [A_FILE, B_FILE, C_FILE].iter().enumerate() {
        n.publish(i, msg(HUBS[i], "hamlink-route", 1, None, f));
    }
    let t = n.table(0);
    assert_eq!(t["2001:db8:200::/56"], "BBB1");
    assert_eq!(
        t["2001:db8:300::/56"], "BBB1",
        "rf 10 + rf 10 beats the tunnel at 100"
    );
    assert_eq!(
        n.table(2)["2001:db8:100::/56"],
        "BBB1",
        "and C reaches A through B"
    );
    assert!(!t.contains_key("2001:db8:100::/56"), "own block is local");
    // B's link to C fails; B and C each republish without it. One flood later A has the tunnel route.
    let b2: &[u8] = b"hub BBB1 2001:db8:200::/56\nlink AAA1 rf 10\n";
    n.publish(1, msg("BBB1", "hamlink-route", 2, Some(B_FILE), b2));
    assert_eq!(
        n.table(0)["2001:db8:300::/56"],
        "CCC1",
        "B alone says it lost C, and C does not list B back"
    );
    assert_eq!(n.table(0)["2001:db8:200::/56"], "BBB1");
    let c2: &[u8] = b"hub CCC1 2001:db8:300::/56\nlink AAA1 tunnel 100\n";
    n.publish(2, msg("CCC1", "hamlink-route", 2, Some(C_FILE), c2));
    assert_eq!(n.table(0)["2001:db8:300::/56"], "CCC1");
    assert_eq!(
        n.table(2)["2001:db8:200::/56"],
        "AAA1",
        "C now reaches B through A"
    );
    // the link heals
    n.publish(1, msg("BBB1", "hamlink-route", 3, Some(b2), B_FILE));
    n.publish(2, msg("CCC1", "hamlink-route", 3, Some(c2), C_FILE));
    assert_eq!(n.table(0)["2001:db8:300::/56"], "BBB1");
    assert!(n.r[0].take_errors().is_empty());
}

// Tests [@ANCHOR: hams_net_router_set_interest]
// Tests [@ANCHOR: hams_net_router_set_deprecated]
// Tests [@ANCHOR: hams_net_router_errors]
// Tests [@ANCHOR: hams_net_flood_followed]
// Tests [@ANCHOR: hams_net_flood_hub_list_channel]
// Tests [@ANCHOR: hams_net_flood_member_grants_channel]
// Tests [@ANCHOR: hams_net_flood_hub_grants_channel]
#[test]
fn grant_lists_and_hub_list_flood_in_and_a_withdrawn_hub_and_a_bad_file_are_handled() {
    let mut n = Net::new();
    for (i, f) in [A_FILE, B_FILE, C_FILE].iter().enumerate() {
        n.publish(i, msg(HUBS[i], "hamlink-route", 1, None, f));
    }
    // B attaches a member /60 inside its block (granted by B) and one granted by hams.com outside every block.
    let b2: &[u8] = b"hub BBB1 2001:db8:200::/56\nlink AAA1 rf 10\nlink CCC1 rf 10\nattach 2001:db8:200:10::/60\nattach 2001:db8:ff00:10::/60\n";
    n.publish(1, msg("BBB1", "hamlink-route", 2, Some(B_FILE), b2));
    let wanted: BTreeSet<Prefix> = [
        Prefix::parse("2001:db8:ff00:10::/60").unwrap(),
        Prefix::parse("2001:db8:200:10::/60").unwrap(),
    ]
    .into();
    n.r[0].set_interest(wanted);
    n.r[0].tick(&no_keys, 1000);
    assert!(
        !n.table(0).contains_key("2001:db8:ff00:10::/60"),
        "no grant yet"
    );
    n.publish(
        2,
        msg(
            "hams.com",
            "hamlink-grants",
            1,
            None,
            b"hamlink-grants 1\ngrant K6BP 2001:db8:ff00:10::/60 1\n",
        ),
    );
    assert_eq!(
        n.table(0)["2001:db8:ff00:10::/60"],
        "BBB1",
        "the hams.com grant flooded to A"
    );
    assert!(
        n.table(0).len() == 3,
        "the /60 inside B's /56 takes B's path and needs no route: {:?}",
        n.table(0)
    );
    // B's own grant list adds nothing beyond its block, a bad grant list is logged and changes nothing.
    n.publish(1, msg("BBB1", "hamlink-grants", 1, None, b"junk\n"));
    assert!(n.r[0]
        .take_errors()
        .iter()
        .any(|e| e.contains("BBB1 grants")));
    // the deprecation list drops the /60
    n.r[0].set_deprecated(
        [Prefix::parse("2001:db8:ff00:10::/60").unwrap()].into(),
        BTreeSet::new(),
    );
    n.r[0].tick(&no_keys, 1000);
    assert!(!n.table(0).contains_key("2001:db8:ff00:10::/60"));
    // B is withdrawn from the hub list: its block and what is behind it go.
    let l2 = b"hamlink-hubs 1\nhub AAA1 2001:db8:100::/56\nhub CCC1 2001:db8:300::/56\n";
    n.publish(0, msg("hams.com", "hamlink-hubs", 1, None, l2));
    let t = n.table(0);
    assert_eq!(
        t.keys().cloned().collect::<Vec<_>>(),
        vec!["2001:db8:300::/56"],
        "{t:?}"
    );
    assert_eq!(t["2001:db8:300::/56"], "CCC1", "C is reached directly now");
}

// Tests [@ANCHOR: hams_net_liveness]
// Tests [@ANCHOR: hams_net_liveness_rf_hello]
// Tests [@ANCHOR: hams_net_liveness_tunnel]
// Tests [@ANCHOR: hams_net_liveness_up]
// Tests [@ANCHOR: hams_net_own_file]
#[test]
fn liveness_decides_which_links_a_hub_lists() {
    let links = vec![
        ("BBB1".to_string(), LinkKind::Rf, 10),
        ("BBB1".to_string(), LinkKind::Tunnel, 100),
        ("CCC1".to_string(), LinkKind::Tunnel, 100),
    ];
    let block = Prefix::parse("2001:db8:100::/56").unwrap();
    let mut live = Liveness::default();
    let file = |l: &Liveness, now| {
        String::from_utf8(own_file("AAA1", block, &links, l, &BTreeSet::new(), now)).unwrap()
    };
    assert_eq!(
        file(&live, 0),
        "hub AAA1 2001:db8:100::/56\n",
        "nothing seen: no links"
    );
    live.rf_hello("BBB1", 100);
    live.tunnel_handshake_age("BBB1", Some(30));
    live.tunnel_handshake_age("CCC1", Some(179));
    assert_eq!(
        file(&live, 130),
        "hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\nlink BBB1 tunnel 100\nlink CCC1 tunnel 100\n"
    );
    // RF hellos stop: down after three missed (180 s); tunnel handshake ages past 3 minutes.
    assert!(live.up("BBB1", LinkKind::Rf, 279));
    assert!(!live.up("BBB1", LinkKind::Rf, 280));
    live.tunnel_handshake_age("CCC1", Some(181));
    assert_eq!(
        file(&live, 280),
        "hub AAA1 2001:db8:100::/56\nlink BBB1 tunnel 100\n"
    );
    live.tunnel_handshake_age("BBB1", None);
    assert_eq!(file(&live, 280), "hub AAA1 2001:db8:100::/56\n");
}

// Tests [@ANCHOR: hams_net_lsdb_hub_calls]
// Tests [@ANCHOR: hams_net_router_remove_peer]
#[test]
fn routing_files_age_out_after_three_days_but_the_lists_stay() {
    let mut n = Net::new();
    for (i, f) in [A_FILE, B_FILE, C_FILE].iter().enumerate() {
        n.publish(i, msg(HUBS[i], "hamlink-route", 1, None, f));
    }
    n.publish(
        2,
        msg("hams.com", "hamlink-grants", 1, None, b"hamlink-grants 1\n"),
    );
    assert_eq!(n.table(0).len(), 2);
    n.r[0].remove_peer(1);
    n.r[0].tick(&no_keys, 1000 + MAX_AGE_SECS + 1);
    assert!(
        n.table(0).is_empty(),
        "every hub went silent, so no routes: {:?}",
        n.table(0)
    );
    assert!(n.r[0].node().file(&member_grants_channel()).is_some());
}

// Tests [@ANCHOR: hams_net_router_set_neighbour_down]
// Tests [@ANCHOR: hams_net_lsdb_set_neighbour_down]
#[test]
fn a_dead_neighbour_loses_its_routes_at_once_and_an_alternate_path_takes_over() {
    let mut n = Net::new();
    for (i, f) in [A_FILE, B_FILE, C_FILE].iter().enumerate() {
        n.publish(i, msg(HUBS[i], "hamlink-route", 1, None, f));
    }
    assert_eq!(n.table(0)["2001:db8:200::/56"], "BBB1");
    assert_eq!(n.table(0)["2001:db8:300::/56"], "BBB1");
    // A sees B die: no file is republished, A's own adjacency decides. C stays reachable by the tunnel, B only through C.
    n.r[0].set_neighbour_down("BBB1", true);
    n.r[0].tick(&no_keys, 1001);
    let t = n.table(0);
    assert_eq!(t["2001:db8:300::/56"], "CCC1");
    assert_eq!(
        t["2001:db8:200::/56"], "CCC1",
        "B is still reachable through C"
    );
    // B is also gone from C's side: nothing is left through B
    n.r[0].set_neighbour_down("CCC1", true);
    n.r[0].tick(&no_keys, 1002);
    assert!(n.table(0).is_empty(), "no neighbour up, no route");
    // heard again
    n.r[0].set_neighbour_down("BBB1", false);
    n.r[0].set_neighbour_down("CCC1", false);
    n.r[0].tick(&no_keys, 1003);
    assert_eq!(n.table(0)["2001:db8:300::/56"], "BBB1");
}

fn resolve_rotated(m: &Message) -> Option<Signer> {
    let mut s = resolve(m)?;
    if m.cert_fingerprint == [8; 32] {
        s.serial = vec![2];
        s.not_before = 5;
    }
    Some(s)
}

fn msg_cert(name_ns: &str, seq: u64, file: &[u8], fp: u8) -> Message {
    let mut m = msg(name_ns, "hamlink-route", seq, None, file);
    m.cert_fingerprint = [fp; 32];
    m.issued_at = if fp == 8 { 6 } else { 1 };
    let sig: Signature = key().sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

// Tests [@ANCHOR: hams_net_router_changed]
// Tests [@ANCHOR: hams_net_bcast_seq_accept]
#[test]
fn a_rotated_hub_certificate_restarting_at_the_loaded_seq_still_reloads_the_file() {
    let list = parse_hub_list(LIST.as_bytes()).unwrap();
    let mut r = Router::new("AAA1", list, Fake::default());
    r.add_peer(1);
    let feed = |r: &mut Router<Fake>, m: Message| {
        r.handle(1, Wire::Push(m), &resolve_rotated, &no_keys, 1000);
    };
    feed(&mut r, msg_cert("AAA1", 1, A_FILE, 9));
    feed(&mut r, msg_cert("BBB1", 1, B_FILE, 9));
    assert!(r
        .installer()
        .table
        .keys()
        .any(|p| p.to_string() == "2001:db8:200::/56"));
    // B rotates its certificate (a later notBefore restarts seq at 1) and now lists no link to A.
    let b2: &[u8] = b"hub BBB1 2001:db8:200::/56\n";
    feed(&mut r, msg_cert("BBB1", 1, b2, 8));
    assert!(
        !r.installer()
            .table
            .keys()
            .any(|p| p.to_string() == "2001:db8:200::/56"),
        "the new file replaced the old, so the route is gone"
    );
}

// Tests [@ANCHOR: hams_net_shadow_bgp_route]
// Tests [@ANCHOR: hams_net_shadow_parse_bgp]
// Tests [@ANCHOR: hams_net_shadow_diff]
// Tests [@ANCHOR: hams_net_shadow_compare]
// Tests [@ANCHOR: hams_net_shadow_describe]
// Tests [@ANCHOR: hams_net_shadow_report]
// Tests [@ANCHOR: hams_node_linkstate_shadow_report] (the binary's function only reads `ip` and prints what `report` returns)
#[test]
fn shadow_run_computed_routes_equal_the_bgp_routes_of_the_same_topology_and_differences_are_named()
{
    use hams_net_bcast::iproute::Hop;
    use hams_net_bcast::shadow::{compare, describe, parse_bgp, Diff};
    let mut n = Net::new();
    for (i, f) in [A_FILE, B_FILE, C_FILE].iter().enumerate() {
        n.publish(i, msg(HUBS[i], "hamlink-route", 1, None, f));
    }
    // router A reaches B and C over the one RF device, through B's link-local address; the tunnel to C is not the best path
    let hops: std::collections::HashMap<String, Hop> = [
        (
            "BBB1",
            Hop {
                dev: "eth1".into(),
                via: Some("fe80::b".parse().unwrap()),
            },
        ),
        (
            "CCC1",
            Hop {
                dev: "wg0".into(),
                via: None,
            },
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    // what BIRD holds for the same topology (a link-state route is IPv6; the table also has a default and a continuation line)
    let bgp_text = "2001:db8:200::/56 via fe80::b dev eth1 metric 32 pref medium\n\
                    2001:db8:300::/56 via fe80::b dev eth1 metric 32 pref medium\n\
                    default via fe80::1 dev eth0 metric 1024\n\tnexthop via fe80::9 dev eth2 weight 1\n";
    let bgp = parse_bgp(bgp_text);
    assert_eq!(bgp.len(), 2, "the default and the continuation are skipped");
    let installed = n.r[0].installed();
    assert_eq!(
        compare(installed, &hops, &bgp),
        vec![],
        "computed routes equal BGP's"
    );
    // BGP sends C's block over the tunnel, has a block we did not compute and lacks one we did
    let other = parse_bgp(
        "2001:db8:200::/56 via fe80::b dev eth1\n2001:db8:300::/56 dev wg0\n2001:db8:999::/48 dev eth1\n",
    );
    let diffs = compare(installed, &hops, &other[..1]);
    assert_eq!(diffs.len(), 1);
    assert!(matches!(&diffs[0], Diff::OnlyComputed(p) if p.to_string() == "2001:db8:300::/56"));
    let diffs = compare(installed, &hops, &other);
    assert_eq!(diffs.len(), 2);
    assert!(matches!(&diffs[0], Diff::Differ { computed, .. } if computed == "BBB1"));
    assert!(matches!(&diffs[1], Diff::OnlyBgp(_)));
    assert_eq!(
        describe(&diffs[0]),
        "2001:db8:300::/56: computed through BBB1, BGP through - dev wg0"
    );
    assert_eq!(
        describe(&diffs[1]),
        "2001:db8:999::/48: BGP has it, not computed"
    );
    assert_eq!(
        describe(&Diff::OnlyComputed(
            Prefix::parse("2001:db8:1::/48").unwrap()
        )),
        "2001:db8:1::/48: computed, BGP has none"
    );
    // a computed route through a neighbour with no hop entry never matches
    let no_hops = std::collections::HashMap::new();
    assert_eq!(compare(installed, &no_hops, &bgp).len(), 2);
    // the report prints once per change
    let mut last = None;
    let first = hams_net_bcast::shadow::report(installed, &hops, bgp_text, &mut last);
    assert_eq!(first, vec!["2 computed, 2 BGP, 0 differ".to_string()]);
    assert!(hams_net_bcast::shadow::report(installed, &hops, bgp_text, &mut last).is_empty());
    let changed = hams_net_bcast::shadow::report(installed, &hops, "", &mut last);
    assert_eq!(changed.len(), 3, "{changed:?}");
}

// Tests [@ANCHOR: hams_net_router_set_delegations]
// Tests [@ANCHOR: hams_net_flood_refollow]
// Tests [@ANCHOR: hams_net_router_follow]
// Tests [@ANCHOR: hams_net_router_issuers]
// Tests [@ANCHOR: hams_net_lsdb_remove_issuer]
// Tests [@ANCHOR: hams_net_flood_issuer_list_channel]
// Tests [@ANCHOR: hams_net_flood_issuer_grants_channel]
// Tests [@ANCHOR: hams_net_flood_set_issuers]
#[test]
fn a_delegated_issuers_channels_are_followed_and_its_hub_routes_in() {
    use hams_net_bcast::delegation::{Delegation, Proof};
    let mut n = Net::new();
    let a: &[u8] =
        b"hub AAA1 2001:db8:100::/56\nlink BBB1 rf 10\nlink CCC1 tunnel 100\nlink DDD1 rf 10\n";
    let d: &[u8] = b"hub DDD1 2001:db8:900::/56\nlink AAA1 rf 10\n";
    n.publish(0, msg("AAA1", "hamlink-route", 1, None, a));
    n.publish(1, msg("BBB1", "hamlink-route", 1, None, B_FILE));
    n.publish(2, msg("CCC1", "hamlink-route", 1, None, C_FILE));
    // before any delegation the club's channels are not followed: nothing is stored or routed
    n.publish(
        2,
        msg(
            "club",
            "hamlink-hubs",
            1,
            None,
            b"hamlink-hubs 1\nhub DDD1 2001:db8:900::/56\n",
        ),
    );
    n.publish(2, msg("DDD1", "hamlink-route", 1, None, d));
    assert!(!n.table(0).contains_key("2001:db8:900::/56"));
    // hams.com delegates 2001:db8:900::/48 to the club (router 0 verified it); the channels are fetched from a neighbour
    let deleg = vec![Delegation {
        prefix: Prefix::parse("2001:db8:900::/48").unwrap(),
        issuer: "club".into(),
        proof: Proof::Anchor,
    }];
    for r in 0..3 {
        n.r[r].set_delegations(deleg.clone());
    }
    n.publish(
        2,
        msg(
            "club",
            "hamlink-hubs",
            2,
            None,
            b"hamlink-hubs 1\nhub DDD1 2001:db8:900::/56\n",
        ),
    );
    n.publish(2, msg("DDD1", "hamlink-route", 2, None, d));
    assert_eq!(n.table(0)["2001:db8:900::/56"], "DDD1");
    // the delegation is withdrawn: the club's hub stops routing
    n.r[0].set_delegations(vec![]);
    n.r[0].tick(&no_keys, 1000);
    assert!(!n.table(0).contains_key("2001:db8:900::/56"));
    assert!(n.r[0].take_errors().is_empty());
}
