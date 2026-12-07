//! Nearest-first ranking of host-table addresses (design note `docs/design/hams-net-host-tables.md` in hams_shared, section
//! 4.3): the Babel route reader (AREDN `dump-installed-routes` lines), the 25 percent cost bands with 10 percent hysteresis, the
//! class tiebreak LAN < tunnel < RF, and the eight-nearest cut. Pure functions; polling Babel and rewriting dnsmasq's file are
//! the caller's (node package or relay).

use crate::hosts::Entry;
use std::collections::HashMap;
use std::net::IpAddr;

/// Most addresses of one family kept for a name (merge rule 5).
pub const MAX_PER_FAMILY: usize = 8;
/// Babel's infinity: a route at or above this metric is unreachable.
const INFINITY: u32 = 65535;
/// AREDN's wired cost, the unit of the band formula.
const BASE_COST: f64 = 96.0;
/// Band width: 25 percent.
const BAND_STEP: f64 = 1.25;
/// An address leaves its band only when its cost is more than 10 percent beyond the band's edge.
const HYSTERESIS: f64 = 1.1;
/// AREDN installs the mesh routes in this routing table; tables 21 and 22 hold the supernode and WAN defaults.
const MESH_TABLE: u32 = 20;

// [@ANCHOR: hams_net_rank_class]
/// What kind of link a route leaves by; breaks ties inside a band, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Wired LAN (every interface that is not a tunnel or RF).
    Lan,
    /// WireGuard, `tun` or GRE tunnel.
    Tunnel,
    /// Radio: `wlan*`, `br-wifi`, `br-fast`.
    Rf,
}

// [@ANCHOR: hams_net_rank_class_of_iface]
/// The class of an AREDN interface name: `wg*`, `tun*`, `gre*` tunnel; `wlan*`, `br-wifi`, `br-fast` RF; the rest LAN.
pub fn class_of_iface(name: &str) -> Class {
    if ["wg", "tun", "gre"].iter().any(|p| name.starts_with(p)) {
        Class::Tunnel
    } else if name.starts_with("wlan") || name == "br-wifi" || name == "br-fast" {
        Class::Rf
    } else {
        Class::Lan
    }
}

// [@ANCHOR: hams_net_rank_route]
/// One route: destination prefix, Babel metric (0 for a directly connected subnet) and the class of its interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// Network address.
    pub prefix: IpAddr,
    /// Prefix length.
    pub len: u8,
    /// Babel metric; 0 means directly connected.
    pub metric: u32,
    /// Link class of the interface.
    pub class: Class,
}

// [@ANCHOR: hams_net_rank_parse_routes]
/// Read AREDN `dump-installed-routes` output: `add route <id> prefix <p/len> ... installed yes ... metric <m> ... table <t> if <ifname>`.
/// Only installed routes of table 20 below the infinite metric count; every other line is ignored.
pub fn parse_routes(text: &str) -> Vec<Route> {
    text.lines().filter_map(parse_route_line).collect()
}

// [@ANCHOR: hams_net_rank_parse_route_line]
/// One `add route` line, or `None` when it is not an installed finite table-20 route.
fn parse_route_line(line: &str) -> Option<Route> {
    let mut t = line.split_whitespace();
    if t.next()? != "add" || t.next()? != "route" {
        return None;
    }
    let (mut prefix, mut installed, mut metric, mut table, mut iface) =
        (None, false, None, None, None);
    while let Some(k) = t.next() {
        match k {
            "prefix" => prefix = t.next(),
            "installed" => installed = t.next() == Some("yes"),
            "metric" => metric = t.next().and_then(|v| v.parse::<u32>().ok()),
            "table" => table = t.next().and_then(|v| v.parse::<u32>().ok()),
            "if" => iface = t.next(),
            _ => {}
        }
    }
    let (addr, len) = prefix?.split_once('/')?;
    let metric = metric?;
    if !installed || table? != MESH_TABLE || metric >= INFINITY {
        return None;
    }
    Some(Route {
        prefix: addr.parse().ok()?,
        len: len.parse().ok()?,
        metric,
        class: class_of_iface(iface?),
    })
}

// [@ANCHOR: hams_net_rank_contains]
/// True when `addr` lies inside `prefix/len` (same family only).
pub(crate) fn contains(prefix: &IpAddr, len: u8, addr: &IpAddr) -> bool {
    let (p, a, bits) = match (prefix, addr) {
        (IpAddr::V4(p), IpAddr::V4(a)) => (u32::from(*p) as u128, u32::from(*a) as u128, 32u32),
        (IpAddr::V6(p), IpAddr::V6(a)) => (u128::from(*p), u128::from(*a), 128u32),
        _ => return false,
    };
    let len = (len as u32).min(bits);
    if len == 0 {
        return true;
    }
    let shift = bits - len;
    (p >> shift) == (a >> shift)
}

// [@ANCHOR: hams_net_rank_rank_kind]
/// Where an address sits: on a connected subnet, in a cost band, or with no route (last).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// Directly connected (cost 0).
    Local,
    /// `floor(log(cost / 96) / log(1.25))`.
    Band(i32),
    /// No route, or an infinite metric.
    Unreachable,
}

// [@ANCHOR: hams_net_rank_band]
/// The band of a Babel cost (about 25 percent wide). Cost 0 is [`Rank::Local`].
pub fn band(cost: u32) -> Rank {
    if cost == 0 {
        return Rank::Local;
    }
    Rank::Band((cost as f64 / BASE_COST).ln().div_euclid(BAND_STEP.ln()) as i32)
}

/// Cost range `[low, high)` of a band.
fn edges(b: i32) -> (f64, f64) {
    (
        BASE_COST * BAND_STEP.powi(b),
        BASE_COST * BAND_STEP.powi(b + 1),
    )
}

// [@ANCHOR: hams_net_rank_ranker]
/// The ranker's memory: the band each address held last time, which gives the hysteresis.
#[derive(Debug, Default)]
pub struct Ranker {
    prev: HashMap<IpAddr, Rank>,
}

impl Ranker {
    /// A ranker that has seen nothing; every address gets its band fresh.
    pub fn new() -> Self {
        Self::default()
    }

    // [@ANCHOR: hams_net_rank_locate]
    /// Rank and class of one address: the cost of its longest matching route (lowest metric among equals), banded with hysteresis
    /// against the band it held last time.
    fn locate(&self, addr: &IpAddr, routes: &[Route]) -> (Rank, Class) {
        let best = routes
            .iter()
            .filter(|r| contains(&r.prefix, r.len, addr))
            .min_by_key(|r| (std::cmp::Reverse(r.len), r.metric));
        let Some(r) = best else {
            return (Rank::Unreachable, Class::Rf);
        };
        let fresh = band(r.metric);
        let rank = match (self.prev.get(addr), fresh) {
            (Some(Rank::Band(old)), Rank::Band(_)) => {
                let (lo, hi) = edges(*old);
                let c = r.metric as f64;
                if c >= lo / HYSTERESIS && c < hi * HYSTERESIS {
                    Rank::Band(*old)
                } else {
                    fresh
                }
            }
            _ => fresh,
        };
        (rank, r.class)
    }

    // [@ANCHOR: hams_net_rank_rank]
    /// Reorder a merged table nearest first. Per name and per family the addresses sort by `(rank, class, canonical order)` and at
    /// most eight are kept; an address with no route sorts last and is kept. Names stay in canonical order, IPv4 before IPv6.
    /// With no routes at all the result is the canonical order.
    pub fn rank(&mut self, entries: &[Entry], routes: &[Route]) -> Vec<Entry> {
        let mut sorted = entries.to_vec();
        sorted.sort();
        sorted.dedup();
        let mut out = Vec::with_capacity(sorted.len());
        let mut seen = HashMap::new();
        let mut i = 0;
        while i < sorted.len() {
            let name = &sorted[i].name;
            let end = sorted[i..]
                .iter()
                .position(|e| &e.name != name)
                .map_or(sorted.len(), |n| i + n);
            for v6 in [false, true] {
                let mut group: Vec<(Rank, Class, &Entry)> = sorted[i..end]
                    .iter()
                    .filter(|e| e.addr.is_ipv6() == v6)
                    .map(|e| {
                        let (rank, class) = self.locate(&e.addr, routes);
                        (rank, class, e)
                    })
                    .collect();
                group.sort_by_key(|(rank, class, _)| (*rank, *class));
                for (rank, _, e) in group.into_iter().take(MAX_PER_FAMILY) {
                    seen.insert(e.addr, rank);
                    out.push(e.clone());
                }
            }
            i = end;
        }
        self.prev = seen;
        out
    }
}
