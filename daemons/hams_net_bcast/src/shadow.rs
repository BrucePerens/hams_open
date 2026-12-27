//! Shadow run of the link-state router beside BIRD (HAM-0024 section 14, third step): the routes the router computed, which it
//! does not install, are compared with the routes BIRD put in the kernel (`ip -6 route show proto bird`). Pure: the caller reads
//! the kernel text and prints the differences.

use crate::iproute::Hop;
use crate::lsdb::Route;
use crate::routing::Prefix;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::Ipv6Addr;

// [@ANCHOR: hams_net_shadow_bgp_route]
/// One BGP route of the kernel table: the destination, the gateway and the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BgpRoute {
    /// The destination prefix.
    pub prefix: Prefix,
    /// The gateway; none for a route through a point-to-point device.
    pub via: Option<Ipv6Addr>,
    /// Interface name.
    pub dev: String,
}

// [@ANCHOR: hams_net_shadow_parse_bgp]
/// Read `ip -6 route show proto bird` text: `PREFIX [via GW] dev IF ...`. A line without a prefix (`default`, `unreachable`, a
/// multipath continuation) or without a device is skipped.
pub fn parse_bgp(text: &str) -> Vec<BgpRoute> {
    text.lines()
        .filter_map(|line| {
            let mut t = line.split_whitespace();
            let prefix = Prefix::parse(t.next()?)?;
            let (mut via, mut dev) = (None, None);
            while let Some(w) = t.next() {
                match w {
                    "via" => via = t.next().and_then(|v| v.parse().ok()),
                    "dev" => dev = t.next(),
                    _ => {}
                }
            }
            Some(BgpRoute {
                prefix,
                via,
                dev: dev?.to_string(),
            })
        })
        .collect()
}

// [@ANCHOR: hams_net_shadow_diff]
/// One disagreement between the computed routes and BGP's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Diff {
    /// The router computed a route that BGP has none for.
    OnlyComputed(Prefix),
    /// BGP has a route that the router did not compute.
    OnlyBgp(Prefix),
    /// Both have the prefix and send it through different first hops.
    Differ {
        /// The destination.
        prefix: Prefix,
        /// The neighbour the router would use.
        computed: String,
        /// The gateway and device BGP uses.
        bgp: (Option<Ipv6Addr>, String),
    },
}

// [@ANCHOR: hams_net_shadow_compare]
/// The disagreements, in prefix order. Only IPv6 prefixes are compared (BIRD's table is read with `-6`). A computed route whose
/// neighbour has no entry in `hops` differs from any BGP route.
pub fn compare(
    computed: &BTreeMap<Prefix, Route>,
    hops: &HashMap<String, Hop>,
    bgp: &[BgpRoute],
) -> Vec<Diff> {
    let theirs: BTreeMap<Prefix, &BgpRoute> = bgp.iter().map(|b| (b.prefix, b)).collect();
    let mine: BTreeMap<Prefix, &Route> = computed
        .iter()
        .filter(|(p, _)| p.addr.is_ipv6())
        .map(|(p, r)| (*p, r))
        .collect();
    let all: BTreeSet<Prefix> = theirs.keys().chain(mine.keys()).copied().collect();
    all.into_iter()
        .filter_map(|p| match (mine.get(&p), theirs.get(&p)) {
            (Some(_), None) => Some(Diff::OnlyComputed(p)),
            (None, Some(_)) => Some(Diff::OnlyBgp(p)),
            (Some(r), Some(b)) => {
                let same = hops
                    .get(&r.next_hop)
                    .is_some_and(|h| h.dev == b.dev && h.via == b.via);
                (!same).then(|| Diff::Differ {
                    prefix: p,
                    computed: r.next_hop.clone(),
                    bgp: (b.via, b.dev.clone()),
                })
            }
            (None, None) => None,
        })
        .collect()
}

// [@ANCHOR: hams_net_shadow_describe]
/// One line of text for a disagreement.
pub fn describe(d: &Diff) -> String {
    match d {
        Diff::OnlyComputed(p) => format!("{p}: computed, BGP has none"),
        Diff::OnlyBgp(p) => format!("{p}: BGP has it, not computed"),
        Diff::Differ {
            prefix,
            computed,
            bgp,
        } => format!(
            "{prefix}: computed through {computed}, BGP through {} dev {}",
            bgp.0.map_or("-".into(), |v| v.to_string()),
            bgp.1
        ),
    }
}

// [@ANCHOR: hams_net_shadow_report]
/// The log lines for BIRD's table `bgp_text` against the computed routes: nothing when the disagreements are the same as in `last`,
/// else a summary and one line per disagreement; `last` is then replaced.
pub fn report(
    computed: &BTreeMap<Prefix, Route>,
    hops: &HashMap<String, Hop>,
    bgp_text: &str,
    last: &mut Option<Vec<Diff>>,
) -> Vec<String> {
    let bgp = parse_bgp(bgp_text);
    let diffs = compare(computed, hops, &bgp);
    if last.as_ref() == Some(&diffs) {
        return Vec::new();
    }
    let mut out = vec![format!(
        "{} computed, {} BGP, {} differ",
        computed.len(),
        bgp.len(),
        diffs.len()
    )];
    out.extend(diffs.iter().map(describe));
    *last = Some(diffs);
    out
}
