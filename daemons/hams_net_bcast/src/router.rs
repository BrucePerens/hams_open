//! A hub-side Hamlink router: the flood [`Node`], the link-state [`Lsdb`] and the route [`Installer`] joined (HAM-0024 sections 5 to 9),
//! plus link liveness and the file a hub publishes about its own links. Sans-IO like the node: the caller owns sockets, the hello
//! timer, the certificate lookup and the clock.

use crate::flood::{
    hub_grants_channel, hub_list_channel, hub_revoked_channel, member_grants_channel,
    route_channel, Node, Out, Peer, Wire,
};
use crate::hub_cert::parse_hub_revoked;
use crate::lsdb::{reconcile, Installer, KeyFn, Lsdb, Route};
use crate::routing::{
    canonical, grant_owners, grant_prefixes, parse_grant_list, parse_hub_list, Attach, Grants,
    HubList, LinkKind, Prefix, RoutingFile,
};
use crate::{ChannelId, Message, Signer};
use std::collections::{BTreeMap, BTreeSet, HashMap};

// [@ANCHOR: hams_net_router]
/// One hub's router. `me` must be in the hub list: its own routing file is where its links come from.
pub struct Router<I: Installer> {
    me: String,
    node: Node,
    db: Lsdb,
    inst: I,
    installed: BTreeMap<Prefix, Route>,
    interest: BTreeSet<Prefix>,
    grants: Grants,
    /// Who each /60 of the hams.com grant list and of each hub's list went to; merged into `grants.owners` (hams.com's list wins).
    com_owners: BTreeMap<Prefix, String>,
    hub_owners: BTreeMap<String, BTreeMap<Prefix, String>>,
    /// Each hub's grant list with the callsigns, as last loaded.
    grant_calls: HashMap<String, BTreeSet<(String, Prefix, u64)>>,
    /// Each hub's `hamlink-hub-revoked` file, as last loaded (a bad file keeps the last good one); none held means nothing revoked.
    hub_revoked: HashMap<String, Vec<u8>>,
    /// The hub list in force.
    list: HubList,
    /// The `seq` and hash of each channel's file as last loaded into the database, so a file is parsed once (a rotated certificate restarts `seq`, so the hash must tell a new file of the same `seq`).
    loaded: HashMap<ChannelId, (u64, [u8; 32])>,
    errors: Vec<String>,
}

impl<I: Installer> Router<I> {
    // [@ANCHOR: hams_net_router_new]
    /// A router that starts from the hub list shipped in its package (the bootstrap of HAM-0024 section 5).
    pub fn new(me: &str, snapshot: HubList, inst: I) -> Self {
        let mut r = Router {
            me: me.to_string(),
            node: Node::new(&[]),
            db: Lsdb::default(),
            inst,
            installed: BTreeMap::new(),
            interest: BTreeSet::new(),
            grants: Grants::default(),
            com_owners: BTreeMap::new(),
            hub_owners: BTreeMap::new(),
            grant_calls: HashMap::new(),
            hub_revoked: HashMap::new(),
            list: HubList::default(),
            loaded: HashMap::new(),
            errors: Vec::new(),
        };
        r.use_hub_list(snapshot);
        r
    }

    // [@ANCHOR: hams_net_router_use_hub_list]
    /// Follow the hubs of this list and forget what belonged to hubs that left it.
    fn use_hub_list(&mut self, list: HubList) {
        let calls: Vec<&str> = list.hubs.iter().map(|(c, _)| c.as_str()).collect();
        self.node.set_hubs(&calls);
        self.grants.hub.retain(|h, _| calls.contains(&h.as_str()));
        self.hub_owners.retain(|h, _| calls.contains(&h.as_str()));
        self.grant_calls.retain(|h, _| calls.contains(&h.as_str()));
        self.hub_revoked.retain(|h, _| calls.contains(&h.as_str()));
        self.loaded.retain(|c, _| {
            calls.iter().any(|h| {
                route_channel(h) == *c
                    || hub_grants_channel(h) == *c
                    || hub_revoked_channel(h) == *c
            }) || *c == hub_list_channel()
                || *c == member_grants_channel()
        });
        self.db.set_hub_list(list.clone());
        self.list = list;
    }

    /// The flood node, for serving heads and files to neighbours and for the caller's own publishing.
    pub fn node(&mut self) -> &mut Node {
        &mut self.node
    }

    // [@ANCHOR: hams_net_router_set_interest]
    /// The /60s this router's own members and peers use: the install policy (HAM-0024 section 9, decision 6 default).
    pub fn set_interest(&mut self, interest: BTreeSet<Prefix>) {
        self.interest = interest;
    }

    // [@ANCHOR: hams_net_router_set_deprecated]
    /// The deprecation list as the caller holds it (HAM-0025).
    pub fn set_deprecated(&mut self, prefixes: BTreeSet<Prefix>, hubs: BTreeSet<String>) {
        self.db.set_deprecated(prefixes, hubs);
    }

    // [@ANCHOR: hams_net_router_add_peer]
    /// A neighbour came up.
    pub fn add_peer(&mut self, p: Peer) -> Vec<Out> {
        self.node.add_peer(p)
    }

    // [@ANCHOR: hams_net_router_remove_peer]
    /// A neighbour went down.
    pub fn remove_peer(&mut self, p: Peer) {
        self.node.remove_peer(p);
    }

    // [@ANCHOR: hams_net_router_set_neighbour_down]
    /// The local adjacency to `call` went down or came up: the next refresh computes paths without (or with) it, so routes over a
    /// dead neighbour are withdrawn without waiting for a hub's file (HAM-0024 section 6).
    pub fn set_neighbour_down(&mut self, call: &str, down: bool) {
        self.db.set_neighbour_down(call, down);
    }

    // [@ANCHOR: hams_net_router_handle]
    /// One frame from a neighbour (or [`crate::flood::LOCAL`]): flood it, then bring the database and the kernel table up to date.
    pub fn handle(
        &mut self,
        from: Peer,
        w: Wire,
        resolve: &dyn Fn(&Message) -> Option<Signer>,
        keys: &KeyFn<'_>,
        now: u64,
    ) -> Vec<Out> {
        let out = self.node.handle(from, w, resolve, now);
        self.refresh(keys);
        out
    }

    // [@ANCHOR: hams_net_router_tick]
    /// The hello timer (60 s): flood tick, then refresh, which also retries any route change that failed.
    pub fn tick(&mut self, keys: &KeyFn<'_>, now: u64) -> Vec<Out> {
        let out = self.node.tick(now);
        self.refresh(keys);
        out
    }

    // [@ANCHOR: hams_net_router_errors]
    /// Route-change and file errors since the last call, for the log.
    pub fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }

    /// The routes the kernel table holds now.
    pub fn installed(&self) -> &BTreeMap<Prefix, Route> {
        &self.installed
    }

    /// The route installer (a fake in tests).
    pub fn installer(&self) -> &I {
        &self.inst
    }

    // [@ANCHOR: hams_net_router_changed]
    /// The stored file of `channel`, remembered as loaded, when its `seq` or content is not the one loaded last.
    fn changed(&mut self, channel: &ChannelId) -> Option<Vec<u8>> {
        let (seq, bytes) = self.node.file(channel)?;
        let key = (seq, crate::sha256(bytes));
        if self.loaded.get(channel) == Some(&key) {
            return None;
        }
        let bytes = bytes.to_vec();
        self.loaded.insert(*channel, key);
        Some(bytes)
    }

    // [@ANCHOR: hams_net_router_refresh]
    /// Load every newly stored list and routing file into the database (a bad file keeps the last good one), forget hubs the node
    /// aged out, then install the computed routes.
    fn refresh(&mut self, keys: &KeyFn<'_>) {
        if let Some(b) = self.changed(&hub_list_channel()) {
            match parse_hub_list(&b) {
                Ok(l) => self.use_hub_list(l),
                Err(e) => self
                    .errors
                    .push(format!("hub list: line {}: {}", e.line, e.reason)),
            }
        }
        if let Some(b) = self.changed(&member_grants_channel()) {
            match parse_grant_list(&b) {
                Ok(g) => {
                    self.grants.hams_com = grant_prefixes(&g);
                    self.com_owners = grant_owners(&g).collect();
                }
                Err(e) => self
                    .errors
                    .push(format!("member grants: line {}: {}", e.line, e.reason)),
            }
        }
        let hubs: Vec<String> = self.hubs();
        for h in &hubs {
            if let Some(b) = self.changed(&hub_grants_channel(h)) {
                match parse_grant_list(&b) {
                    Ok(g) => {
                        self.grants.hub.insert(h.clone(), grant_prefixes(&g));
                        self.hub_owners
                            .insert(h.clone(), grant_owners(&g).collect());
                        self.grant_calls.insert(h.clone(), g);
                    }
                    Err(e) => self
                        .errors
                        .push(format!("{h} grants: line {}: {}", e.line, e.reason)),
                }
            }
            if let Some(b) = self.changed(&hub_revoked_channel(h)) {
                match parse_hub_revoked(&b) {
                    Ok(_) => {
                        self.hub_revoked.insert(h.clone(), b);
                    }
                    Err(e) => self
                        .errors
                        .push(format!("{h} revoked: line {}: {}", e.line, e.reason)),
                }
            }
            let ch = route_channel(h);
            if self.node.file(&ch).is_none() {
                if self.loaded.remove(&ch).is_some() {
                    self.db.remove_file(h);
                }
            } else if let Some(b) = self.changed(&ch) {
                if let Err(e) = self.db.set_file(h, &b) {
                    self.errors
                        .push(format!("{h} routes: line {}: {}", e.line, e.reason));
                }
            }
        }
        self.grants.owners = self
            .hub_owners
            .values()
            .flatten()
            .chain(&self.com_owners)
            .map(|(p, c)| (*p, c.clone()))
            .collect();
        self.db.set_grants(self.grants.clone());
        let wanted = self.db.compute(&self.me, &self.interest, keys);
        let errs = reconcile(&mut self.installed, &wanted, &mut self.inst);
        self.errors.extend(errs);
    }

    // [@ANCHOR: hams_net_router_hub_revoked_file]
    /// The `hamlink-hub-revoked` file of `hub` as last loaded (so hams-ssh-certs can read it); none held is `None`.
    pub fn hub_revoked_file(&self, hub: &str) -> Option<&[u8]> {
        self.hub_revoked.get(hub).map(Vec::as_slice)
    }

    // [@ANCHOR: hams_net_router_admit_hub_issued]
    /// Whether the neighbour `peer` presenting `chain` (its router certificate, then the hub certificate) is admitted as a router of `attached_hub`
    /// (HAM-0026 section 4): the lists this router holds are the context, the operator's /60 is the one `attached_hub`'s grant list gives its
    /// callsign, and the hub's time comes from the latest message held of the hub's channels when `now` (the router's reliable clock) is none.
    /// A list not held refuses nothing.
    #[cfg(feature = "x509")]
    pub fn admit_hub_issued(
        &self,
        store: &crate::certs::CertStore,
        peer: &str,
        chain: &[Vec<u8>],
        attached_hub: &str,
        now: Option<u64>,
    ) -> Result<(), crate::hub_cert::Refusal> {
        use crate::hub_cert::Refusal;
        let [router, hub] = chain else {
            return Err(Refusal::ChainFailed);
        };
        let msgs: Vec<Message> = [
            route_channel(attached_hub),
            hub_grants_channel(attached_hub),
            hub_revoked_channel(attached_hub),
        ]
        .iter()
        .filter_map(|c| self.node.serve_head(c).cloned())
        .collect();
        let operator = store.cert_callsign(router).ok_or(Refusal::ChainFailed)?;
        // the certificate must be the neighbour's own: a chain is public, so another station could show it
        if !operator.eq_ignore_ascii_case(peer) {
            return Err(Refusal::NotAttached);
        }
        let mut last = Err(Refusal::NoGrant);
        // the grants of the operator's own callsign on the hub's list: a /60 granted to another callsign says nothing about this certificate
        for (_, member, _) in self
            .grant_calls
            .get(attached_hub)
            .into_iter()
            .flatten()
            .filter(|(c, _, _)| *c == operator)
        {
            last = store.accept_hub_router(
                router,
                hub,
                &crate::certs::HubAdmission {
                    attached_hub,
                    list: &self.list,
                    grants: &self.grants,
                    member: *member,
                    hub_revoked: self.hub_revoked.get(attached_hub).map(Vec::as_slice),
                    messages: &msgs,
                    now,
                },
            );
            if last.is_ok() {
                break;
            }
        }
        last
    }

    /// The callsigns of the hub list in force.
    fn hubs(&self) -> Vec<String> {
        self.db.hub_calls()
    }
}

/// A tunnel is down when its WireGuard handshake is older than this (seconds; the keepalive is 25 s).
pub const TUNNEL_DEAD_SECS: u64 = 180;
/// An RF neighbour is down after three missed hellos of 60 s.
pub const RF_DEAD_SECS: u64 = 180;

// [@ANCHOR: hams_net_liveness]
/// What this hub has seen of its neighbours: the last RF hello and the WireGuard handshake age (HAM-0024 section 6).
#[derive(Default)]
pub struct Liveness {
    rf_hello: HashMap<String, u64>,
    tunnel_age: HashMap<String, u64>,
}

impl Liveness {
    // [@ANCHOR: hams_net_liveness_rf_hello]
    /// A hello arrived from this neighbour at monotonic second `now`.
    pub fn rf_hello(&mut self, call: &str, now: u64) {
        self.rf_hello.insert(call.to_string(), now);
    }

    // [@ANCHOR: hams_net_liveness_tunnel]
    /// The caller read the age in seconds of the neighbour's latest WireGuard handshake (`None`: never).
    pub fn tunnel_handshake_age(&mut self, call: &str, age: Option<u64>) {
        match age {
            Some(a) => self.tunnel_age.insert(call.to_string(), a),
            None => self.tunnel_age.remove(call),
        };
    }

    // [@ANCHOR: hams_net_liveness_up]
    /// Whether the link to this neighbour counts as up now.
    pub fn up(&self, call: &str, kind: LinkKind, now: u64) -> bool {
        match kind {
            LinkKind::Tunnel => self
                .tunnel_age
                .get(call)
                .is_some_and(|a| *a < TUNNEL_DEAD_SECS),
            LinkKind::Rf => self
                .rf_hello
                .get(call)
                .is_some_and(|t| now.saturating_sub(*t) < RF_DEAD_SECS),
        }
    }
}

// [@ANCHOR: hams_net_own_file]
/// The routing file a hub publishes: its block, the configured links that are up now, and its attachments. The hub publishes it (a
/// new `seq`) when the bytes differ from the last published, and at least every 24 hours.
pub fn own_file(
    me: &str,
    block: Prefix,
    links: &[(String, LinkKind, u32)],
    live: &Liveness,
    attaches: &BTreeSet<Attach>,
    now: u64,
) -> Vec<u8> {
    let mut f = RoutingFile::default();
    f.hubs.insert((me.to_string(), block));
    for (c, k, cost) in links {
        if live.up(c, *k, now) {
            f.links.insert((c.clone(), *k, *cost));
        }
    }
    f.attaches = attaches.clone();
    canonical(&f)
}
