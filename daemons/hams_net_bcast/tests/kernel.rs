//! Kernel-route ranker tests.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::hosts::Entry;
use hams_net_bcast::kernel::*;

fn e(name: &str, a: &str) -> Entry {
    Entry {
        name: name.into(),
        addr: a.parse().unwrap(),
    }
}

fn order(v: &[Entry]) -> Vec<String> {
    v.iter().map(|e| e.addr.to_string()).collect()
}

const IP4: &str = "\
default via 192.168.1.1 dev eth0 metric 100
10.8.0.0/24 dev wg0 proto kernel scope link src 10.8.0.2
10.50.0.0/16 via 10.8.0.1 dev wg0 metric 50
192.168.1.0/24 dev br-lan proto kernel scope link src 192.168.1.5
172.16.0.0/16 via 192.168.1.9 dev br-lan metric 20
blackhole 203.0.113.0/24
10.60.0.0/16 dev wlan0 scope link
garbage
";

// Tests [@ANCHOR: hams_net_kernel_parse_routes]
// Tests [@ANCHOR: hams_net_kernel_route]
// Tests [@ANCHOR: hams_net_kernel_parse_line]
#[test]
fn parses_ip_route_lines() {
    let r = parse_routes(IP4);
    assert_eq!(r.len(), 6);
    assert_eq!(r[0].len, 0);
    assert!(!r[0].onlink);
    assert_eq!(r[0].priority, 100);
    assert!(r[3].onlink);
    assert!(parse_routes(
        "default via fe80::1 dev eth0 metric 1024\n2001:db8::/64 dev br-lan\n2001:db8::5 dev wg0\n"
    )
    .iter()
    .all(|x| x.prefix.is_ipv6()));
}

// Tests [@ANCHOR: hams_net_kernel_rank]
// Tests [@ANCHOR: hams_net_kernel_key]
#[test]
fn on_link_lan_then_tunnel_then_other_then_priority() {
    let routes = parse_routes(IP4);
    let t = vec![
        e("gw.k6bp.ham", "8.8.8.8"),      // default via eth0: other, priority 100
        e("gw.k6bp.ham", "172.16.1.1"),   // routed LAN: other, priority 20
        e("gw.k6bp.ham", "10.50.1.1"),    // via tunnel, priority 50
        e("gw.k6bp.ham", "10.8.0.9"),     // on-link tunnel, priority 0
        e("gw.k6bp.ham", "192.168.1.77"), // on-link LAN
        e("gw.k6bp.ham", "10.60.0.1"),    // on-link RF: other, priority 0
        e("gw.k6bp.ham", "2001:db8::1"),  // no v6 route: last in its family
    ];
    let out = rank(&t, &routes);
    assert_eq!(
        order(&out),
        [
            "192.168.1.77",
            "10.8.0.9",
            "10.50.1.1",
            "10.60.0.1",
            "172.16.1.1",
            "8.8.8.8",
            "2001:db8::1"
        ]
    );
}

#[test]
fn unreachable_sorts_last_and_stays() {
    let routes = parse_routes("10.8.0.0/24 dev br-lan\n");
    let t = vec![e("x.k6bp.ham", "10.9.0.1"), e("x.k6bp.ham", "10.8.0.1")];
    assert_eq!(order(&rank(&t, &routes)), ["10.8.0.1", "10.9.0.1"]);
}

#[test]
fn keeps_eight_per_family() {
    let t: Vec<Entry> = (1..=10)
        .map(|i| e("x.k6bp.ham", &format!("10.0.0.{i}")))
        .collect();
    assert_eq!(rank(&t, &[]).len(), 8);
}

// Tests [@ANCHOR: hams_net_kernel_parse_line]
// `ip -6 route` prints a default route of a tunnel with no `via` and no colon ("default dev wg0 metric 1024 pref medium"):
// it is the IPv6 default route, not the IPv4 one.
#[test]
fn ipv6_default_route_without_a_gateway_is_ipv6() {
    let r = parse_routes("default dev wg0 metric 1024 pref medium\n");
    assert_eq!(r.len(), 1);
    assert!(r[0].prefix.is_ipv6());
    let ranked = rank(&[e("a.ham", "2001:db8::1"), e("a.ham", "2001:db8::2")], &r);
    assert_eq!(ranked.len(), 2);
}

// Tests [@ANCHOR: hams_net_kernel_parse_line]
#[test]
fn ipv4_default_through_an_ipv6_gateway_stays_ipv4() {
    let r = parse_routes("default via inet6 fe80::1 dev eth0 metric 100\n");
    assert!(r[0].prefix.is_ipv4());
}
