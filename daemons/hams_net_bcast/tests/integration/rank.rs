//! Nearest-first ranker tests: the Babel line reader, bands, hysteresis, class tiebreak and the eight-address cut.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::hosts::Entry;
use hams_net_bcast::rank::*;
use std::net::IpAddr;

fn e(name: &str, a: &str) -> Entry {
    Entry {
        name: name.into(),
        addr: a.parse::<IpAddr>().unwrap(),
    }
}

fn route(prefix: &str, len: u8, metric: u32, class: Class) -> Route {
    Route {
        prefix: prefix.parse().unwrap(),
        len,
        metric,
        class,
    }
}

fn addrs(v: &[Entry]) -> Vec<String> {
    v.iter().map(|e| e.addr.to_string()).collect()
}

// Tests [@ANCHOR: hams_net_rank_class_of_iface]
// Tests [@ANCHOR: hams_net_rank_class]
#[test]
fn interface_classes() {
    assert_eq!(class_of_iface("wg0"), Class::Tunnel);
    assert_eq!(class_of_iface("tun3"), Class::Tunnel);
    assert_eq!(class_of_iface("gre1"), Class::Tunnel);
    assert_eq!(class_of_iface("wlan0"), Class::Rf);
    assert_eq!(class_of_iface("br-wifi"), Class::Rf);
    assert_eq!(class_of_iface("br-fast"), Class::Rf);
    assert_eq!(class_of_iface("eth0.2"), Class::Lan);
    assert!(Class::Lan < Class::Tunnel && Class::Tunnel < Class::Rf);
}

// Tests [@ANCHOR: hams_net_rank_parse_routes]
// Tests [@ANCHOR: hams_net_rank_parse_route_line]
// Tests [@ANCHOR: hams_net_rank_contains]
// Tests [@ANCHOR: hams_net_rank_route]
#[test]
fn parses_only_installed_table_20_finite_routes() {
    let text = "\
add route a1 prefix 10.1.1.5/32 from 0.0.0.0/0 installed yes id 00:11 metric 128 refmetric 96 via fe80::1 nexthop 10.9.9.1 table 20 if br-fast
add route a2 prefix 10.1.1.6/32 from 0.0.0.0/0 installed no id 00:11 metric 128 refmetric 96 via fe80::1 nexthop 10.9.9.1 table 20 if br-fast
add route a3 prefix 10.1.1.7/32 from 0.0.0.0/0 installed yes id 00:11 metric 65535 refmetric 96 via fe80::1 nexthop 10.9.9.1 table 20 if br-fast
add route a4 prefix 0.0.0.0/0 from 0.0.0.0/0 installed yes id 00:11 metric 300 refmetric 96 via fe80::1 nexthop 10.9.9.1 table 22 if eth0.1
add neighbour n1 address fe80::1 if wg0 reach ffff cost 206
garbage
add route a5 prefix 10.2.0.0/16 from 0.0.0.0/0 installed yes id 00:11 metric 206 refmetric 96 via fe80::2 nexthop 10.9.9.2 table 20 if wg0
";
    assert_eq!(
        parse_routes(text),
        vec![
            route("10.1.1.5", 32, 128, Class::Rf),
            route("10.2.0.0", 16, 206, Class::Tunnel)
        ]
    );
}

// Tests [@ANCHOR: hams_net_rank_band]
// Tests [@ANCHOR: hams_net_rank_rank_kind]
#[test]
fn bands_are_25_percent_wide() {
    assert_eq!(band(0), Rank::Local);
    assert_eq!(band(96), Rank::Band(0));
    assert_eq!(band(110), Rank::Band(0));
    assert_eq!(band(130), Rank::Band(1));
    assert_eq!(band(206), Rank::Band(3));
    assert!(Rank::Local < Rank::Band(-5) && Rank::Band(40) < Rank::Unreachable);
}

// Tests [@ANCHOR: hams_net_rank_rank]
// Tests [@ANCHOR: hams_net_rank_locate]
// Tests [@ANCHOR: hams_net_rank_ranker]
#[test]
fn nearest_first_with_unreachable_last_and_ipv6_after_costed() {
    let routes = vec![
        route("10.1.0.0", 16, 500, Class::Rf),
        route("10.2.0.0", 16, 100, Class::Rf),
        route("10.2.3.0", 24, 300, Class::Rf), // longest prefix wins even if dearer
        route("10.3.0.0", 24, 0, Class::Lan),
    ];
    let t = vec![
        e("gw.k6bp.ham", "10.1.0.1"),
        e("gw.k6bp.ham", "10.2.3.4"),
        e("gw.k6bp.ham", "10.9.9.9"),
        e("gw.k6bp.ham", "10.3.0.7"),
        e("gw.k6bp.ham", "2001:db8::2"),
        e("gw.k6bp.ham", "2001:db8::1"),
        e("gw.k6bp.ham", "10.2.9.9"),
    ];
    let out = Ranker::new().rank(&t, &routes);
    assert_eq!(
        addrs(&out),
        [
            "10.3.0.7",
            "10.2.9.9",
            "10.2.3.4",
            "10.1.0.1",
            "10.9.9.9",
            "2001:db8::1",
            "2001:db8::2"
        ]
    );
}

#[test]
fn no_routes_keeps_canonical_order() {
    let t = vec![
        e("b.k6bp.ham", "10.0.0.2"),
        e("a.k6bp.ham", "10.0.0.9"),
        e("b.k6bp.ham", "10.0.0.1"),
    ];
    let out = Ranker::new().rank(&t, &[]);
    assert_eq!(
        out.iter()
            .map(|x| format!("{} {}", x.addr, x.name))
            .collect::<Vec<_>>(),
        [
            "10.0.0.9 a.k6bp.ham",
            "10.0.0.1 b.k6bp.ham",
            "10.0.0.2 b.k6bp.ham"
        ]
    );
}

#[test]
fn class_breaks_ties_inside_a_band_lan_tunnel_rf() {
    // 128 (br-fast RF) and 130 (tunnel metric) share a band; so does a LAN route at 120
    let routes = vec![
        route("10.0.1.1", 32, 128, Class::Rf),
        route("10.0.2.1", 32, 128, Class::Tunnel),
        route("10.0.3.1", 32, 128, Class::Lan),
    ];
    let t = vec![
        e("x.k6bp.ham", "10.0.1.1"),
        e("x.k6bp.ham", "10.0.2.1"),
        e("x.k6bp.ham", "10.0.3.1"),
    ];
    let out = Ranker::new().rank(&t, &routes);
    assert_eq!(addrs(&out), ["10.0.3.1", "10.0.2.1", "10.0.1.1"]);
}

#[test]
fn noisy_metric_inside_a_band_never_reorders() {
    let t = vec![e("x.k6bp.ham", "10.0.1.1"), e("x.k6bp.ham", "10.0.2.1")];
    let mut r = Ranker::new();
    let first = r.rank(
        &t,
        &[
            route("10.0.1.1", 32, 130, Class::Rf),
            route("10.0.2.1", 32, 150, Class::Rf),
        ],
    );
    // both in band 1 (120..150) or 2: use the order from the first run as the reference
    let again = r.rank(
        &t,
        &[
            route("10.0.1.1", 32, 135, Class::Rf),
            route("10.0.2.1", 32, 148, Class::Rf),
        ],
    );
    assert_eq!(first, again);
}

#[test]
fn hysteresis_needs_ten_percent_beyond_the_edge() {
    let t = vec![e("x.k6bp.ham", "10.0.1.1"), e("x.k6bp.ham", "10.0.2.1")];
    let steady = route("10.0.2.1", 32, 200, Class::Rf);
    let mut r = Ranker::new();
    // 10.0.1.1 at 115 is band 0 (96..120), ahead of 200
    assert_eq!(
        addrs(&r.rank(&t, &[route("10.0.1.1", 32, 115, Class::Rf), steady.clone()])),
        ["10.0.1.1", "10.0.2.1"]
    );
    // 125 crosses the edge at 120 by under 10 percent: still band 0; ties 200? no, 200 is a later band anyway
    let near = r.rank(&t, &[route("10.0.1.1", 32, 125, Class::Rf), steady.clone()]);
    assert_eq!(addrs(&near), ["10.0.1.1", "10.0.2.1"]);
    // Compare with a competitor sitting in band 1 (120..150): stays behind while 10.0.1.1 holds band 0
    let rival = route("10.0.2.1", 32, 121, Class::Rf);
    let held = r.rank(&t, &[route("10.0.1.1", 32, 125, Class::Rf), rival.clone()]);
    assert_eq!(addrs(&held), ["10.0.1.1", "10.0.2.1"]);
    // A fresh ranker puts both in band 1: canonical order breaks the tie, and 10.0.1.1 is first anyway; swap the roles
    let t2 = vec![e("x.k6bp.ham", "10.0.0.9"), e("x.k6bp.ham", "10.0.1.1")];
    let mut r2 = Ranker::new();
    r2.rank(
        &t2,
        &[
            route("10.0.1.1", 32, 115, Class::Rf),
            route("10.0.0.9", 32, 121, Class::Rf),
        ],
    );
    // 10.0.1.1 (band 0) is ahead of 10.0.0.9 (band 1); now 10.0.1.1 drifts to 125 (within 10 percent): still ahead
    let still = r2.rank(
        &t2,
        &[
            route("10.0.1.1", 32, 125, Class::Rf),
            route("10.0.0.9", 32, 121, Class::Rf),
        ],
    );
    assert_eq!(addrs(&still), ["10.0.1.1", "10.0.0.9"]);
    // 140 is more than 10 percent beyond 120 (132): it moves to band 1, and the canonical order puts 10.0.0.9 first
    let moved = r2.rank(
        &t2,
        &[
            route("10.0.1.1", 32, 140, Class::Rf),
            route("10.0.0.9", 32, 121, Class::Rf),
        ],
    );
    assert_eq!(addrs(&moved), ["10.0.0.9", "10.0.1.1"]);
}

#[test]
fn keeps_the_eight_nearest_per_family() {
    let mut t = Vec::new();
    let mut routes = Vec::new();
    for i in 1..=10u32 {
        t.push(e("big.k6bp.ham", &format!("10.0.0.{i}")));
        routes.push(route(
            &format!("10.0.0.{i}"),
            32,
            (100.0 * 1.4f64.powi(11 - i as i32)) as u32,
            Class::Rf,
        ));
    }
    t.push(e("big.k6bp.ham", "2001:db8::1"));
    let out = Ranker::new().rank(&t, &routes);
    let v4: Vec<_> = addrs(&out)
        .into_iter()
        .filter(|a| !a.contains(':'))
        .collect();
    assert_eq!(v4.len(), 8);
    assert_eq!(v4[0], "10.0.0.10");
    assert!(!v4.contains(&"10.0.0.1".to_string()) && !v4.contains(&"10.0.0.2".to_string()));
    assert!(addrs(&out).contains(&"2001:db8::1".to_string()));
}
