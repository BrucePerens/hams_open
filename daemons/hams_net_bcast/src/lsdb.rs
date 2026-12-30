//! The link-state database and path computation of a Hamlink router (HAM-0024 sections 5 to 9): the hub routing files it holds,
//! the hub list, the two grant lists and the deprecation list; the checks that decide which announcements count; shortest path
//! first over the two-way links; and the install step that makes the kernel table match the result. Pure: the caller feeds files
//! (already verified by the flood node), resolves member certificates and does the real route changes behind [`Installer`].

use crate::delegation::{entitled, Delegation, Entitled};
use crate::routing::{
    attach_covered, parse, two_way, winning_claim, Claim, Grants, HubList, ParseError, Prefix,
    RoutingFile,
};
use p256::ecdsa::VerifyingKey;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

// [@ANCHOR: hams_net_lsdb_route]
/// A route to install: the destination, the hub that carries it, the neighbour to send through and the path cost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// The destination prefix: a hub block or an attached member /60.
    pub prefix: Prefix,
    /// The hub that announces it.
    pub hub: String,
    /// The first hop: the neighbour hub on the best path (the hub itself for a neighbour).
    pub next_hop: String,
    /// Sum of the link costs along the path.
    pub cost: u32,
}

// [@ANCHOR: hams_net_lsdb_member_key]
/// A member certificate as the caller resolved it from a fingerprint: its key, its `notBefore` and the callsign in its Subject.
pub type MemberKey = (VerifyingKey, u64, String);

// [@ANCHOR: hams_net_struct_key_fn]
/// Resolves an `attach` line's certificate fingerprint and the chain the line presents in-band to a [`MemberKey`].
pub type KeyFn<'a> = dyn Fn(&str, &[Vec<u8>]) -> Option<MemberKey> + 'a;

// [@ANCHOR: hams_net_lsdb]
/// What a router knows: hub files by callsign, the hub list, the grant lists and the deprecation list.
#[derive(Default)]
pub struct Lsdb {
    hub_list: HubList,
    grants: Grants,
    deprecated: BTreeSet<Prefix>,
    deprecated_hubs: BTreeSet<String>,
    files: BTreeMap<String, RoutingFile>,
    /// Neighbours of the local router whose adjacency is down: no path starts over them.
    down: BTreeSet<String>,
    /// The verified delegations; a second issuer counts only inside a block one of them gives it.
    delegations: Vec<Delegation>,
    /// The hub list and grants of each issuer other than hams.com, by issuer name.
    issuers: BTreeMap<String, (HubList, Grants)>,
}

// [@ANCHOR: hams_net_struct_hub_entry]
/// One hub as the database sees it: its block and the lists of the issuer that entitles it (`None` for hams.com's own).
struct HubEntry<'a> {
    block: Prefix,
    list: &'a HubList,
    grants: &'a Grants,
    issuer: Option<&'a str>,
}

impl Lsdb {
    // [@ANCHOR: hams_net_lsdb_set_hub_list]
    /// A new hub list. Files of hubs no longer listed are dropped.
    pub fn set_hub_list(&mut self, list: HubList) {
        self.hub_list = list;
        self.drop_unlisted_files();
    }

    // [@ANCHOR: hams_net_lsdb_set_issuer]
    /// The hub list and grant lists of another issuer (a holder of delegated space). Its hubs and members count only inside a
    /// block a delegation gives that issuer (see [`Lsdb::set_delegations`]); hams.com's own lists are not checked this way.
    pub fn set_issuer(&mut self, issuer: &str, list: HubList, grants: Grants) {
        self.issuers.insert(issuer.to_string(), (list, grants));
        self.drop_unlisted_files();
    }

    // [@ANCHOR: hams_net_lsdb_remove_issuer]
    /// Forget an issuer's lists (its delegation ended).
    pub fn remove_issuer(&mut self, issuer: &str) {
        self.issuers.remove(issuer);
        self.drop_unlisted_files();
    }

    // [@ANCHOR: hams_net_lsdb_set_delegations]
    /// The verified delegations in force (proof checking is the caller's job, see `delegation`).
    pub fn set_delegations(&mut self, delegations: Vec<Delegation>) {
        self.delegations = delegations;
    }

    /// Files of hubs that no list names any more are dropped.
    fn drop_unlisted_files(&mut self) {
        let listed: BTreeSet<&str> = std::iter::once(&self.hub_list)
            .chain(self.issuers.values().map(|(l, _)| l))
            .flat_map(|l| l.hubs.iter().map(|(c, _)| c.as_str()))
            .collect();
        self.files.retain(|c, _| listed.contains(c.as_str()));
    }

    // [@ANCHOR: hams_net_lsdb_hub_entries]
    /// Every hub whose block is entitled: hams.com's list as it stands, and each other issuer's hubs whose block lies in a
    /// delegation that names that issuer and wins the prefix (a refused overlap or no cover leaves the hub out). A callsign
    /// already listed by hams.com is not taken from another issuer.
    fn hub_entries(&self) -> BTreeMap<&str, HubEntry<'_>> {
        let mut out = BTreeMap::new();
        for (c, b) in &self.hub_list.hubs {
            out.insert(
                c.as_str(),
                HubEntry {
                    block: *b,
                    list: &self.hub_list,
                    grants: &self.grants,
                    issuer: None,
                },
            );
        }
        for (name, (list, grants)) in &self.issuers {
            for (c, b) in &list.hubs {
                if !out.contains_key(c.as_str()) && self.issuer_entitles(name, b) {
                    out.insert(
                        c.as_str(),
                        HubEntry {
                            block: *b,
                            list,
                            grants,
                            issuer: Some(name),
                        },
                    );
                }
            }
        }
        out
    }

    /// True when the delegations make `issuer` the one that may entitle `prefix`.
    fn issuer_entitles(&self, issuer: &str, prefix: &Prefix) -> bool {
        matches!(entitled(&self.delegations, prefix), Entitled::By(d) if d.issuer == issuer)
    }

    // [@ANCHOR: hams_net_lsdb_hub_calls]
    /// The callsigns of the hub list in force.
    pub fn hub_calls(&self) -> Vec<String> {
        self.hub_entries().keys().map(|c| c.to_string()).collect()
    }

    // [@ANCHOR: hams_net_lsdb_set_grants]
    /// New grant lists (hams.com's and each hub's), already read into sets of /60s.
    pub fn set_grants(&mut self, grants: Grants) {
        self.grants = grants;
    }

    // [@ANCHOR: hams_net_lsdb_set_deprecated]
    /// The deprecation list: /60s and hub callsigns routers must drop.
    pub fn set_deprecated(&mut self, prefixes: BTreeSet<Prefix>, hubs: BTreeSet<String>) {
        self.deprecated = prefixes;
        self.deprecated_hubs = hubs;
    }

    // [@ANCHOR: hams_net_lsdb_set_file]
    /// A hub's routing file as accepted by the flood node. A file that does not parse is refused whole and the last good one stays.
    pub fn set_file(&mut self, hub: &str, bytes: &[u8]) -> Result<(), ParseError> {
        self.files.insert(hub.to_string(), parse(bytes)?);
        Ok(())
    }

    // [@ANCHOR: hams_net_lsdb_remove_file]
    /// Forget a hub's file (it aged out of the flood node).
    pub fn remove_file(&mut self, hub: &str) {
        self.files.remove(hub);
    }

    // [@ANCHOR: hams_net_lsdb_set_neighbour_down]
    /// Mark the local router's adjacency to `call` down or up (HAM-0024 section 6); a down one is skipped by the next path run.
    pub fn set_neighbour_down(&mut self, call: &str, down: bool) {
        if down {
            self.down.insert(call.to_string());
        } else {
            self.down.remove(call);
        }
    }

    // [@ANCHOR: hams_net_lsdb_usable]
    /// Hubs whose file counts: in the hub list, not deprecated, with a file held.
    fn usable(&self) -> BTreeMap<&str, &RoutingFile> {
        self.hub_entries()
            .into_keys()
            .filter(|c| !self.deprecated_hubs.contains(*c))
            .filter_map(|c| self.files.get(c).map(|f| (c, f)))
            .collect()
    }

    // [@ANCHOR: hams_net_lsdb_paths]
    /// Dijkstra from `me` over links both ends list; an edge costs what its tail lists (the cheaper of rf and tunnel). Returns, per
    /// reachable hub, `(cost, first hop)`. Ties go to the lower callsign, so the result is the same on every router.
    fn paths(&self, me: &str) -> BTreeMap<String, (u32, String)> {
        let hubs = self.usable();
        let mut best: BTreeMap<String, (u32, String)> = BTreeMap::new();
        let mut heap = BinaryHeap::new();
        heap.push(Reverse((0u32, me.to_string(), String::new())));
        while let Some(Reverse((cost, hub, first))) = heap.pop() {
            if best.contains_key(&hub) {
                continue;
            }
            best.insert(hub.clone(), (cost, first.clone()));
            let Some(a) = hubs.get(hub.as_str()) else {
                continue;
            };
            let mut edges: BTreeMap<&str, u32> = BTreeMap::new();
            for (n, _, c) in &a.links {
                let e = edges.entry(n.as_str()).or_insert(*c);
                *e = (*e).min(*c);
            }
            for (n, c) in edges {
                let Some(b) = hubs.get(n) else { continue };
                if best.contains_key(n)
                    || !two_way(&hub, a, n, b)
                    || (hub == me && self.down.contains(n))
                {
                    continue;
                }
                let via = if first.is_empty() { n } else { &first };
                heap.push(Reverse((
                    cost.saturating_add(c),
                    n.to_string(),
                    via.to_string(),
                )));
            }
        }
        best.remove(me);
        best
    }

    // [@ANCHOR: hams_net_lsdb_attachments]
    /// The hub that carries each entitled member /60: not deprecated, covered by a grant, and when several hubs claim one /60 the
    /// winner of the signed-statement rule (`keys` resolves a certificate fingerprint). A claim without a valid statement loses
    /// to one with; equal best claims, or no valid claim among several, give no owner.
    fn attachments(&self, keys: &KeyFn<'_>) -> BTreeMap<Prefix, String> {
        let mut claims: BTreeMap<Prefix, Vec<(&str, Option<Claim>)>> = BTreeMap::new();
        let entries = self.hub_entries();
        for (hub, f) in self.usable() {
            let Some(e) = entries.get(hub) else { continue };
            for a in &f.attaches {
                if self.deprecated.contains(&a.member)
                    || !attach_covered(e.list, e.grants, hub, &a.member)
                    || e.issuer
                        .is_some_and(|i| !self.issuer_entitles(i, &a.member))
                {
                    continue;
                }
                let claim = a.statement.as_ref().and_then(|(gen, sig, fp)| {
                    let (key, not_before, call) = keys(fp, &a.chain)?;
                    // the statement is the grantee's: the certificate's callsign is the one the grant list names for this /60
                    (e.grants.owners.get(&a.member) == Some(&call)).then_some(())?;
                    crate::routing::statement_ok(&key, &a.member, hub, *gen, sig).then(|| Claim {
                        hub: hub.to_string(),
                        not_before,
                        gen: *gen,
                    })
                });
                claims.entry(a.member).or_default().push((hub, claim));
            }
        }
        let mut out = BTreeMap::new();
        for (member, list) in claims {
            if let [(hub, _)] = list.as_slice() {
                out.insert(member, hub.to_string());
                continue;
            }
            let valid: Vec<Claim> = list.into_iter().filter_map(|(_, c)| c).collect();
            if let Some(w) = winning_claim(&valid) {
                out.insert(member, w.hub.clone());
            }
        }
        out
    }

    // [@ANCHOR: hams_net_lsdb_compute]
    /// The routes `me` should have: the block of every reachable hub, and each entitled member /60 in `interest` (the install
    /// policy: only prefixes the router's own members use; a /60 inside a hub block that takes the same path needs no route of its
    /// own, so it is skipped). A prefix with no path is not installed. `me`'s own hub block and attachments are local.
    pub fn compute(&self, me: &str, interest: &BTreeSet<Prefix>, keys: &KeyFn<'_>) -> Vec<Route> {
        let paths = self.paths(me);
        let mut out = Vec::new();
        for (hub, e) in self.hub_entries() {
            if let Some((cost, via)) = paths.get(hub) {
                out.push(Route {
                    prefix: e.block,
                    hub: hub.to_string(),
                    next_hop: via.clone(),
                    cost: *cost,
                });
            }
        }
        for (member, hub) in self.attachments(keys) {
            let Some((cost, via)) = paths.get(&hub) else {
                continue;
            };
            let covered = out
                .iter()
                .any(|r| r.prefix.covers(&member) && r.next_hop == *via && r.hub == hub);
            if interest.contains(&member) && !covered {
                out.push(Route {
                    prefix: member,
                    hub,
                    next_hop: via.clone(),
                    cost: *cost,
                });
            }
        }
        out.sort_by_key(|r| r.prefix);
        out
    }
}

// [@ANCHOR: hams_net_lsdb_installer]
/// The kernel route table (or a fake). Errors are text for the log; the next [`reconcile`] tries again.
pub trait Installer {
    /// Add the route, or replace the one for the same prefix.
    fn install(&mut self, route: &Route) -> Result<(), String>;
    /// Remove the route of this prefix.
    fn remove(&mut self, prefix: &Prefix) -> Result<(), String>;
}

// [@ANCHOR: hams_net_lsdb_reconcile]
/// Make `installed` match `wanted` through `inst`: new and changed routes are installed, routes no longer wanted are removed. A
/// route whose change failed keeps its old entry (or none), so the next call retries it. Returns the error texts.
pub fn reconcile(
    installed: &mut BTreeMap<Prefix, Route>,
    wanted: &[Route],
    inst: &mut dyn Installer,
) -> Vec<String> {
    let mut errs = Vec::new();
    let keep: BTreeSet<Prefix> = wanted.iter().map(|r| r.prefix).collect();
    let gone: Vec<Prefix> = installed
        .keys()
        .filter(|p| !keep.contains(p))
        .copied()
        .collect();
    for p in gone {
        match inst.remove(&p) {
            Ok(()) => {
                installed.remove(&p);
            }
            Err(e) => errs.push(format!("remove {p}: {e}")),
        }
    }
    for r in wanted {
        if installed
            .get(&r.prefix)
            .is_some_and(|i| i.next_hop == r.next_hop)
        {
            installed.insert(r.prefix, r.clone());
            continue;
        }
        match inst.install(r) {
            Ok(()) => {
                installed.insert(r.prefix, r.clone());
            }
            Err(e) => errs.push(format!("install {}: {e}", r.prefix)),
        }
    }
    errs
}
