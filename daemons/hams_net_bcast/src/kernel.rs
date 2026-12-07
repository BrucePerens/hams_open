//! Nearest-first ranking from the kernel routing table, for hosts that are not AREDN nodes (design note
//! `docs/design/hams-net-host-tables.md`, section 4.2). Only the first hop is visible: an address is ranked by the route the
//! kernel would use for it, in the classes on-link LAN, tunnel, anything else, then by route priority. No probing.

use crate::hosts::Entry;
use crate::rank::{class_of_iface, contains, Class, MAX_PER_FAMILY};
use std::net::IpAddr;

// [@ANCHOR: hams_net_kernel_route]
/// One kernel route: destination, whether it is on-link (no gateway), the interface class and the route priority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KernelRoute {
    /// Network address.
    pub prefix: IpAddr,
    /// Prefix length.
    pub len: u8,
    /// No `via` gateway: the destination is on the interface's own link.
    pub onlink: bool,
    /// Class of the interface the route uses.
    pub class: Class,
    /// Route priority (`metric`); lower is better, 0 when not shown.
    pub priority: u32,
}

// [@ANCHOR: hams_net_kernel_parse_routes]
/// Read `ip -4 route show` and `ip -6 route show` text: `<prefix|default> [via GW] dev IF [metric N] ...`. Blackhole, unreachable
/// and prohibit routes, and lines it cannot read, are skipped.
pub fn parse_routes(text: &str) -> Vec<KernelRoute> {
    text.lines().filter_map(parse_line).collect()
}

// [@ANCHOR: hams_net_kernel_parse_line]
/// One `ip route show` line, or `None` for blackhole-type routes and unreadable lines.
fn parse_line(line: &str) -> Option<KernelRoute> {
    let mut t = line.split_whitespace();
    let dest = t.next()?;
    if matches!(dest, "blackhole" | "unreachable" | "prohibit" | "throw") {
        return None;
    }
    let (mut via, mut dev, mut metric) = (false, None, 0u32);
    while let Some(k) = t.next() {
        match k {
            "via" => via = true,
            "dev" => dev = t.next(),
            "metric" => metric = t.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            _ => {}
        }
    }
    let (prefix, len) = match dest {
        "default" => (
            // `ip -6 route` always prints `pref`, which covers a default with no gateway ("default dev wg0 metric 1024 pref medium");
            // an IPv4 default through an IPv6 gateway ("via inet6 fe80::1") stays IPv4.
            (line.split_whitespace().any(|w| w == "pref")
                || (line.contains(':') && !line.contains("inet6")))
            .then(|| "::".parse().ok())
            .flatten()
            .or_else(|| "0.0.0.0".parse().ok())?,
            0,
        ),
        d => match d.split_once('/') {
            Some((a, l)) => (a.parse::<IpAddr>().ok()?, l.parse().ok()?),
            None => {
                let a: IpAddr = d.parse().ok()?;
                (a, if a.is_ipv4() { 32 } else { 128 })
            }
        },
    };
    Some(KernelRoute {
        prefix,
        len,
        onlink: !via,
        class: class_of_iface(dev?),
        priority: metric,
    })
}

// [@ANCHOR: hams_net_kernel_key]
/// Sort key of an address: tier 0 on-link LAN, 1 tunnel, 2 anything else; then priority. No route sorts last.
fn key(addr: &IpAddr, routes: &[KernelRoute]) -> (u8, u32) {
    let best = routes
        .iter()
        .filter(|r| contains(&r.prefix, r.len, addr))
        .min_by_key(|r| (std::cmp::Reverse(r.len), r.priority));
    match best {
        None => (3, 0),
        Some(r) if r.onlink && r.class == Class::Lan => (0, r.priority),
        Some(r) if r.class == Class::Tunnel => (1, r.priority),
        Some(r) => (2, r.priority),
    }
}

// [@ANCHOR: hams_net_kernel_rank]
/// Reorder a merged table nearest first from kernel routes: per name and family by `(tier, priority, canonical order)`, the eight
/// nearest kept, unreachable addresses last. Names stay in canonical order, IPv4 before IPv6. Stateless, so no hysteresis.
pub fn rank(entries: &[Entry], routes: &[KernelRoute]) -> Vec<Entry> {
    let mut sorted = entries.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut out = Vec::with_capacity(sorted.len());
    let mut i = 0;
    while i < sorted.len() {
        let name = &sorted[i].name;
        let end = sorted[i..]
            .iter()
            .position(|e| &e.name != name)
            .map_or(sorted.len(), |n| i + n);
        for v6 in [false, true] {
            let mut group: Vec<&Entry> = sorted[i..end]
                .iter()
                .filter(|e| e.addr.is_ipv6() == v6)
                .collect();
            group.sort_by_key(|e| key(&e.addr, routes));
            out.extend(group.into_iter().take(MAX_PER_FAMILY).cloned());
        }
        i = end;
    }
    out
}
