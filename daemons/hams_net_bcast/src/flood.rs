//! Neighbour flooding and root-hash catch-up of routing channels (HAM-0024 sections 5 and 6, design
//! `docs/proposals/IPV6_LINK_STATE_ROUTING.md`, "Decentralized reliable broadcast"). Sans-IO: [`Node`] takes a frame from a
//! neighbour and returns the frames to send; the caller owns sockets, timers and the certificate lookup. Routing channels
//! are exempt from the future-`issued_at` check (`receive` is called with `now = None`); age is counted on the caller's
//! monotonic clock (seconds), never from `issued_at`.

use crate::{
    channel_id, decode, encode, file_matches, receive, Action, ChannelId, Held, Message, SeqTable,
    Signer,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};

// [@ANCHOR: hams_net_struct_peer]
/// A neighbour (a WireGuard peer or an RF neighbour), numbered by the caller.
pub type Peer = u32;
/// The pseudo-peer a hub's own new message comes from; it is flooded to every neighbour.
pub const LOCAL: Peer = u32::MAX;
/// A hub re-issues its file at least this often (seconds) even when nothing changed.
pub const REFRESH_SECS: u64 = 24 * 3600;
/// A hub with no accepted higher `seq` for this long (seconds, local monotonic clock) is dropped.
pub const MAX_AGE_SECS: u64 = 3 * 24 * 3600;
/// `(channel, seq)` pairs per list page: 24 bytes each, so a page fits one 1200-byte frame.
pub const PAGE: usize = 45;

// [@ANCHOR: hams_net_flood_route_channel]
/// The routing channel of a hub callsign.
pub fn route_channel(callsign: &str) -> ChannelId {
    channel_id(callsign, "hamlink-route")
}

// [@ANCHOR: hams_net_flood_hub_list_channel]
/// The hub list channel `(hams.com, "hamlink-hubs")`.
pub fn hub_list_channel() -> ChannelId {
    channel_id("hams.com", "hamlink-hubs")
}

// [@ANCHOR: hams_net_flood_member_grants_channel]
/// The member-grant channel `(hams.com, "hamlink-grants")`.
pub fn member_grants_channel() -> ChannelId {
    channel_id("hams.com", "hamlink-grants")
}

// [@ANCHOR: hams_net_flood_hub_grants_channel]
/// A hub's own grant channel `(callsign, "hamlink-grants")`.
pub fn hub_grants_channel(callsign: &str) -> ChannelId {
    channel_id(callsign, "hamlink-grants")
}

// [@ANCHOR: hams_net_flood_hub_revoked_channel]
/// A hub's revocation channel `(callsign, "hamlink-hub-revoked")` (HAM-0026 section 6).
pub fn hub_revoked_channel(callsign: &str) -> ChannelId {
    channel_id(callsign, "hamlink-hub-revoked")
}

// [@ANCHOR: hams_net_flood_issuer_list_channel]
/// The hub list channel of a delegated issuer `(issuer, "hamlink-hubs")`.
pub fn issuer_list_channel(issuer: &str) -> ChannelId {
    channel_id(issuer, "hamlink-hubs")
}

// [@ANCHOR: hams_net_flood_issuer_grants_channel]
/// The member-grant channel of a delegated issuer `(issuer, "hamlink-grants")`.
pub fn issuer_grants_channel(issuer: &str) -> ChannelId {
    channel_id(issuer, "hamlink-grants")
}

/// The start of a delegation channel's name; the delegated prefix follows. The namespace is the issuer.
pub const DELEGATION_NAME: &str = "hamlink-delegation ";

// [@ANCHOR: hams_net_flood_delegation_channel]
/// The channel of `issuer`'s delegation record of `prefix`, `(issuer, "hamlink-delegation <prefix>")`.
pub fn delegation_channel(issuer: &str, prefix: &str) -> ChannelId {
    channel_id(issuer, &format!("{DELEGATION_NAME}{prefix}"))
}

// [@ANCHOR: hams_net_flood_followed]
/// Every channel a router follows for these hubs and delegated issuers: the two hams.com lists, each issuer's two lists, and per
/// hub its routing and grant channels.
fn followed(hubs: &[&str], issuers: &[String]) -> HashSet<ChannelId> {
    let mut v: HashSet<ChannelId> = [hub_list_channel(), member_grants_channel()].into();
    for i in issuers {
        v.insert(issuer_list_channel(i));
        v.insert(issuer_grants_channel(i));
    }
    for h in hubs {
        v.insert(route_channel(h));
        v.insert(hub_grants_channel(h));
        v.insert(hub_revoked_channel(h));
    }
    v
}

// [@ANCHOR: hams_net_flood_wire]
/// What neighbours say to each other. Every frame on the wire begins with the sender's callsign ([`encode_frame`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wire {
    /// Liveness plus the root hash of what the sender holds.
    Hello {
        /// Root hash.
        root: [u8; 32],
    },
    /// One page of the sender's `(channel, seq)` list.
    List {
        /// The page.
        entries: Vec<(ChannelId, u64)>,
    },
    /// Ask for the last message held for a channel.
    GetHead {
        /// Channel.
        channel: ChannelId,
    },
    /// A signed message: a flood push or the answer to `GetHead`.
    Push(Message),
    /// Ask for the whole current file of `seq`.
    Fetch {
        /// Channel.
        channel: ChannelId,
        /// Version wanted.
        seq: u64,
    },
    /// The answer to `Fetch`; the receiver checks it against the signed hash.
    File {
        /// The channel.
        channel: ChannelId,
        /// The `seq` of the file.
        seq: u64,
        /// The whole file.
        bytes: Vec<u8>,
    },
    /// The certificates a peer presents to be admitted as a hub-issued router: its own, then the hub certificate (DER).
    Cert {
        /// Leaf first.
        chain: Vec<Vec<u8>>,
    },
}

// [@ANCHOR: hams_net_flood_encode_frame]
/// `callsign` (1-byte length, in clear for station identification), a kind byte, the body.
pub fn encode_frame(station: &str, w: &Wire) -> Vec<u8> {
    let mut b = vec![station.len().min(255) as u8];
    b.extend_from_slice(&station.as_bytes()[..station.len().min(255)]);
    match w {
        Wire::Hello { root } => {
            b.push(0);
            b.extend_from_slice(root);
        }
        Wire::List { entries } => {
            b.push(1);
            for (c, s) in entries {
                b.extend_from_slice(c);
                b.extend_from_slice(&s.to_be_bytes());
            }
        }
        Wire::GetHead { channel } => {
            b.push(2);
            b.extend_from_slice(channel);
        }
        Wire::Push(m) => {
            b.push(3);
            b.extend_from_slice(&encode(m));
        }
        Wire::Fetch { channel, seq } => {
            b.push(4);
            b.extend_from_slice(channel);
            b.extend_from_slice(&seq.to_be_bytes());
        }
        Wire::File {
            channel,
            seq,
            bytes,
        } => {
            b.push(5);
            b.extend_from_slice(channel);
            b.extend_from_slice(&seq.to_be_bytes());
            b.extend_from_slice(bytes);
        }
        Wire::Cert { chain } => {
            b.push(6);
            for c in chain {
                b.extend_from_slice(&(c.len() as u16).to_be_bytes());
                b.extend_from_slice(c);
            }
        }
    }
    b
}

// [@ANCHOR: hams_net_flood_decode_frame]
/// The sender's callsign and the frame, or `None` for anything malformed.
pub fn decode_frame(b: &[u8]) -> Option<(String, Wire)> {
    let n = *b.first()? as usize;
    let station = String::from_utf8(b.get(1..1 + n)?.to_vec()).ok()?;
    let kind = *b.get(1 + n)?;
    let body = b.get(2 + n..)?;
    let id = |x: &[u8]| -> Option<ChannelId> { x.get(..16)?.try_into().ok() };
    let u64at =
        |x: &[u8]| -> Option<u64> { Some(u64::from_be_bytes(x.get(16..24)?.try_into().ok()?)) };
    let w = match kind {
        0 => Wire::Hello {
            root: body.try_into().ok()?,
        },
        1 => {
            if body.len() % 24 != 0 || body.len() / 24 > PAGE {
                return None;
            }
            Wire::List {
                entries: body
                    .chunks(24)
                    .map(|c| Some((id(c)?, u64at(c)?)))
                    .collect::<Option<_>>()?,
            }
        }
        2 if body.len() == 16 => Wire::GetHead { channel: id(body)? },
        3 => Wire::Push(decode(body)?),
        4 if body.len() == 24 => Wire::Fetch {
            channel: id(body)?,
            seq: u64at(body)?,
        },
        5 if body.len() >= 24 => Wire::File {
            channel: id(body)?,
            seq: u64at(body)?,
            bytes: body[24..].to_vec(),
        },
        6 => {
            let mut chain = Vec::new();
            let mut rest = body;
            while !rest.is_empty() {
                let n = usize::from(u16::from_be_bytes(rest.get(..2)?.try_into().ok()?));
                chain.push(rest.get(2..2 + n)?.to_vec());
                rest = &rest[2 + n..];
            }
            if chain.len() > 4 {
                return None;
            }
            Wire::Cert { chain }
        }
        _ => return None,
    };
    Some((station, w))
}

// [@ANCHOR: hams_net_struct_out]
/// A frame to send to one neighbour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Out {
    /// Destination neighbour.
    pub to: Peer,
    /// The frame.
    pub wire: Wire,
}

// [@ANCHOR: hams_net_struct_stored]
struct Stored {
    msg: Message,
    file: Vec<u8>,
    at: u64,
}

// [@ANCHOR: hams_net_struct_pending]
struct Pending {
    msg: Message,
    tries: usize,
}

// [@ANCHOR: hams_net_flood_node]
/// One router's flooding state: the hub channels it follows, what it holds, what it is still fetching.
pub struct Node {
    peers: BTreeSet<Peer>,
    allowed: HashSet<ChannelId>,
    hubs: Vec<String>,
    issuers: Vec<String>,
    /// Delegation channels met from neighbours whose record the caller's `resolve` accepted; followed whatever the lists say.
    delegations: HashSet<ChannelId>,
    /// The routing channels among `allowed`: only these age out (the lists change rarely and stay until replaced).
    route: HashSet<ChannelId>,
    seqs: SeqTable,
    held: HashMap<ChannelId, Stored>,
    pending: HashMap<ChannelId, Pending>,
    /// Highest `seq` each neighbour has shown for a channel (a push or a list entry).
    shown: HashMap<ChannelId, HashMap<Peer, u64>>,
    /// Neighbours reached over RF: a `key:` channel (a holder without a callsign) is never sent to these.
    rf: HashSet<Peer>,
}

impl Node {
    /// A router that follows the routing channels of these hub callsigns (the hub list).
    pub fn new(hubs: &[&str]) -> Node {
        Node {
            peers: BTreeSet::new(),
            allowed: followed(hubs, &[]),
            hubs: hubs.iter().map(|h| h.to_string()).collect(),
            issuers: Vec::new(),
            delegations: HashSet::new(),
            route: hubs.iter().map(|h| route_channel(h)).collect(),
            seqs: SeqTable::default(),
            held: HashMap::new(),
            pending: HashMap::new(),
            shown: HashMap::new(),
            rf: HashSet::new(),
        }
    }

    // [@ANCHOR: hams_net_flood_set_rf]
    /// Mark neighbour `p` as reached over RF (or not). Channels of the `key:` namespace stay off RF; the same content published under a licensed
    /// callsign's namespace is sent (third-party address blocks, HAM-0024 section 8).
    pub fn set_rf(&mut self, p: Peer, rf: bool) {
        if rf {
            self.rf.insert(p);
        } else {
            self.rf.remove(&p);
        }
    }

    // [@ANCHOR: hams_net_flood_rf_filter]
    /// Drop from `out` what may not go to an RF neighbour: a `key:` channel's push, file or list entry.
    fn rf_filter(&self, out: Vec<Out>) -> Vec<Out> {
        let off_rf = |c: &ChannelId| {
            self.held
                .get(c)
                .map(|s| &s.msg)
                .or_else(|| self.pending.get(c).map(|p| &p.msg))
                .is_some_and(|m| m.namespace.starts_with("key:"))
        };
        out.into_iter()
            .filter_map(|mut o| {
                if !self.rf.contains(&o.to) {
                    return Some(o);
                }
                match &mut o.wire {
                    Wire::Push(m) if m.namespace.starts_with("key:") => return None,
                    Wire::File { channel, .. } if off_rf(channel) => return None,
                    Wire::List { entries } => {
                        entries.retain(|(c, _)| !off_rf(c));
                        if entries.is_empty() {
                            return None;
                        }
                    }
                    _ => {}
                }
                Some(o)
            })
            .collect()
    }

    // [@ANCHOR: hams_net_flood_set_hubs]
    /// Replace the followed hubs (a new hub list); the two hams.com lists are always followed. Channels no longer listed are dropped from the store, and their `seq` records with them (also for a hub whose file aged out).
    pub fn set_hubs(&mut self, hubs: &[&str]) {
        self.hubs = hubs.iter().map(|h| h.to_string()).collect();
        self.refollow();
    }

    // [@ANCHOR: hams_net_flood_set_issuers]
    /// Also follow the hub list and grant channels of these delegated issuers (not hams.com); channels of an issuer no longer
    /// named are dropped like those of a hub that left the list.
    pub fn set_issuers(&mut self, issuers: &[&str]) {
        self.issuers = issuers.iter().map(|i| i.to_string()).collect();
        self.refollow();
    }

    // [@ANCHOR: hams_net_flood_refollow]
    /// Recompute the followed channels from the hubs and issuers and drop what is no longer followed.
    fn refollow(&mut self) {
        let hubs: Vec<&str> = self.hubs.iter().map(|h| h.as_str()).collect();
        let old_route = std::mem::replace(
            &mut self.route,
            hubs.iter().map(|h| route_channel(h)).collect(),
        );
        self.allowed = followed(&hubs, &self.issuers);
        self.allowed.extend(self.delegations.iter().copied());
        let (allowed, seqs) = (&self.allowed, &mut self.seqs);
        for c in self
            .held
            .keys()
            .chain(self.pending.keys())
            .chain(old_route.iter())
            .filter(|c| !allowed.contains(*c))
        {
            seqs.forget(c);
        }
        self.held.retain(|c, _| self.allowed.contains(c));
        self.pending.retain(|c, _| self.allowed.contains(c));
        self.seqs.retain(|c| self.allowed.contains(c));
    }

    // [@ANCHOR: hams_net_flood_add_peer]
    /// A neighbour came up: greet it with our root hash.
    pub fn add_peer(&mut self, p: Peer) -> Vec<Out> {
        self.peers.insert(p);
        vec![Out {
            to: p,
            wire: Wire::Hello { root: self.root() },
        }]
    }

    // [@ANCHOR: hams_net_flood_remove_peer]
    /// A neighbour went down.
    pub fn remove_peer(&mut self, p: Peer) {
        self.peers.remove(&p);
        for m in self.shown.values_mut() {
            m.remove(&p);
        }
    }

    // [@ANCHOR: hams_net_flood_root]
    /// SHA-256 over the sorted `(channel id, seq)` of every stored channel (a pending head is not in it).
    pub fn root(&self) -> [u8; 32] {
        let mut v: Vec<_> = self.held.iter().map(|(c, s)| (*c, s.msg.seq)).collect();
        v.sort();
        let mut h = Sha256::new();
        for (c, s) in v {
            h.update(c);
            h.update(s.to_be_bytes());
        }
        h.finalize().into()
    }

    /// The stored file of a channel and its `seq`.
    pub fn file(&self, channel: &ChannelId) -> Option<(u64, &[u8])> {
        self.held
            .get(channel)
            .map(|s| (s.msg.seq, s.file.as_slice()))
    }

    // [@ANCHOR: hams_net_flood_delegation_files]
    /// The delegation records (and withdrawals) held from neighbours, for the caller to verify again and apply.
    pub fn delegation_files(&self) -> Vec<Vec<u8>> {
        let mut v: Vec<_> = self.delegations.iter().collect();
        v.sort();
        v.iter()
            .filter_map(|c| self.held.get(*c).map(|s| s.file.clone()))
            .collect()
    }

    /// Channels with a head still being fetched.
    pub fn pending_channels(&self) -> Vec<ChannelId> {
        self.pending.keys().copied().collect()
    }

    // [@ANCHOR: hams_net_flood_serve_head]
    /// `GET /bcast/<channel>/head`: the last accepted message of a stored channel.
    pub fn serve_head(&self, channel: &ChannelId) -> Option<&Message> {
        self.held.get(channel).map(|s| &s.msg)
    }

    // [@ANCHOR: hams_net_flood_serve_seq]
    /// `GET /bcast/<channel>/<seq>`: the current file, only when `seq` is the stored one.
    pub fn serve_seq(&self, channel: &ChannelId, seq: u64) -> Option<&[u8]> {
        self.held
            .get(channel)
            .filter(|s| s.msg.seq == seq)
            .map(|s| s.file.as_slice())
    }

    // [@ANCHOR: hams_net_flood_serve_delta]
    /// `GET /bcast/<channel>/delta/<seq>`: the stored message when it is the delta to `seq` (one version back only).
    pub fn serve_delta(&self, channel: &ChannelId, seq: u64) -> Option<&Message> {
        self.held
            .get(channel)
            .filter(|s| s.msg.seq == seq && s.msg.delta_format == crate::FORMAT_ZSTD)
            .map(|s| &s.msg)
    }

    // [@ANCHOR: hams_net_flood_handle]
    /// One frame from a neighbour (or [`LOCAL`] for a hub's own new message). `resolve` turns the message's certificate
    /// fingerprint into a [`Signer`] (chain and CRL are the caller's checks); `now` is the caller's monotonic seconds.
    pub fn handle(
        &mut self,
        from: Peer,
        w: Wire,
        resolve: &dyn Fn(&Message) -> Option<Signer>,
        now: u64,
    ) -> Vec<Out> {
        let out = self.handle_any(from, w, resolve, now);
        self.rf_filter(out)
    }

    // [@ANCHOR: hams_net_flood_handle_any]
    fn handle_any(
        &mut self,
        from: Peer,
        w: Wire,
        resolve: &dyn Fn(&Message) -> Option<Signer>,
        now: u64,
    ) -> Vec<Out> {
        match w {
            Wire::Hello { root } if root != self.root() => self.pages(from),
            Wire::Hello { .. } => vec![],
            Wire::List { entries } => {
                let mut out = vec![];
                for (c, seq) in entries {
                    if !self.allowed.contains(&c) {
                        // it may be a delegation channel not met before: only its head says (the push drops any other)
                        out.push(Out {
                            to: from,
                            wire: Wire::GetHead { channel: c },
                        });
                        continue;
                    }
                    self.shown.entry(c).or_default().insert(from, seq);
                    if self.seqs.highest(&c).is_some_and(|h| h >= seq) {
                        continue;
                    }
                    out.push(Out {
                        to: from,
                        wire: Wire::GetHead { channel: c },
                    });
                }
                out
            }
            Wire::GetHead { channel } => self
                .serve_head(&channel)
                .map(|m| {
                    vec![Out {
                        to: from,
                        wire: Wire::Push(m.clone()),
                    }]
                })
                .unwrap_or_default(),
            Wire::Push(m) => self.push(from, m, resolve, now),
            Wire::Fetch { channel, seq } => self
                .serve_seq(&channel, seq)
                .map(|b| {
                    vec![Out {
                        to: from,
                        wire: Wire::File {
                            channel,
                            seq,
                            bytes: b.to_vec(),
                        },
                    }]
                })
                .unwrap_or_default(),
            Wire::File {
                channel,
                seq,
                bytes,
            } => {
                if let Some(p) = self.pending.get(&channel) {
                    if p.msg.seq == seq && file_matches(&bytes, &p.msg.file_sha256) {
                        let msg = self.pending.remove(&channel).map(|p| p.msg);
                        if let Some(msg) = msg {
                            self.held.insert(
                                channel,
                                Stored {
                                    msg,
                                    file: bytes,
                                    at: now,
                                },
                            );
                        }
                    }
                }
                vec![]
            }
            // admission of the peer is the daemon's, not the flood's
            Wire::Cert { .. } => vec![],
        }
    }

    // [@ANCHOR: hams_net_flood_pages]
    fn pages(&self, to: Peer) -> Vec<Out> {
        let mut v: Vec<_> = self.held.iter().map(|(c, s)| (*c, s.msg.seq)).collect();
        v.sort();
        v.chunks(PAGE)
            .map(|c| Out {
                to,
                wire: Wire::List {
                    entries: c.to_vec(),
                },
            })
            .collect()
    }

    // [@ANCHOR: hams_net_flood_push]
    fn push(
        &mut self,
        from: Peer,
        m: Message,
        resolve: &dyn Fn(&Message) -> Option<Signer>,
        now: u64,
    ) -> Vec<Out> {
        let delegation = m.name.starts_with(DELEGATION_NAME);
        if !delegation && !self.allowed.contains(&m.channel) {
            return vec![];
        }
        let Some(signer) = resolve(&m) else {
            return vec![];
        };
        let held = self.held.get(&m.channel).map(|s| Held {
            seq: s.msg.seq,
            bytes: &s.file,
        });
        match receive(&m, &signer, None, &mut self.seqs, held.as_ref()) {
            Action::Drop(_) => return vec![],
            Action::Store(file) => {
                self.pending.remove(&m.channel);
                self.held.insert(
                    m.channel,
                    Stored {
                        msg: m.clone(),
                        file,
                        at: now,
                    },
                );
            }
            Action::Fetch => {
                self.pending.insert(
                    m.channel,
                    Pending {
                        msg: m.clone(),
                        tries: 0,
                    },
                );
            }
        }
        if delegation {
            self.delegations.insert(m.channel);
            self.allowed.insert(m.channel);
        }
        self.shown.entry(m.channel).or_default().insert(from, m.seq);
        self.peers
            .iter()
            .filter(|p| **p != from)
            .map(|p| Out {
                to: *p,
                wire: Wire::Push(m.clone()),
            })
            .collect()
    }

    // [@ANCHOR: hams_net_flood_tick]
    /// Once per hello interval (60 s on RF): drop hubs older than [`MAX_AGE_SECS`], hello every neighbour, and retry every
    /// pending fetch from the next neighbour that showed that `seq` (any neighbour when none did).
    pub fn tick(&mut self, now: u64) -> Vec<Out> {
        self.held
            .retain(|c, s| !self.route.contains(c) || now.saturating_sub(s.at) <= MAX_AGE_SECS);
        let root = self.root();
        let mut out: Vec<_> = self
            .peers
            .iter()
            .map(|p| Out {
                to: *p,
                wire: Wire::Hello { root },
            })
            .collect();
        for (c, p) in self.pending.iter_mut() {
            let mut cand: Vec<Peer> = self
                .shown
                .get(c)
                .map(|m| {
                    m.iter()
                        .filter(|(q, s)| **s >= p.msg.seq && self.peers.contains(q))
                        .map(|(q, _)| *q)
                        .collect()
                })
                .unwrap_or_default();
            if cand.is_empty() {
                cand = self.peers.iter().copied().collect();
            }
            cand.sort();
            if !cand.is_empty() {
                out.push(Out {
                    to: cand[p.tries % cand.len()],
                    wire: Wire::Fetch {
                        channel: *c,
                        seq: p.msg.seq,
                    },
                });
                p.tries += 1;
            }
        }
        out
    }
}

// [@ANCHOR: hams_net_flood_refresh_due]
/// Whether a hub that last issued at monotonic second `last_issue` must re-issue now (24 hour refresh).
pub fn refresh_due(last_issue: u64, now: u64) -> bool {
    now.saturating_sub(last_issue) >= REFRESH_SECS
}
