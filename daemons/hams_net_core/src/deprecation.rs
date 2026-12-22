//! The signed deprecation list (rogue routers' keys and prefixes, revoked member certificates) and its gossip between neighbouring
//! routers; mirrors `hams-node-status` and `docs/proposals/IPV6_DEPRECATION_LIST.md` in hams_com. Documents are self-contained and
//! signed (Ed25519, usign layout), so one received from a neighbour is verified exactly like one from hams.com and ordered by
//! sequence number only, never by clock. The platform supplies [`Crypto`], the transport (UDP 8444, the Hamlink broadcast port: one request datagram, one reply datagram) and the
//! enforcement (evict a peer, add an unreachable route) from the [`Change`]s returned.

use crate::crypto::Crypto;
use serde_json::Value;
use std::collections::BTreeMap;

/// Where neighbours ask for the list (UDP, the same port as the reliable broadcast, on the Internet and on RF alike).
pub const GOSSIP_PORT: u16 = 8444;
/// A reply is at most this many lines and bytes (sent and read alike); a longer chain goes out over repeated requests.
const MAX_LINES: usize = 60;
const MAX_BYTES: usize = 262_144;
/// A reply goes out as one UDP datagram, so it is cut at a whole line under this many bytes (the first line is always sent).
const REPLY_BYTES: usize = 60_000;
/// Refusals kept for `take_log` (the newest): a platform that never drains it (gossip replays) must not grow without bound.
const MAX_LOG_LINES: usize = 32;

/// One listed key. A router peer has `prefixes`; a revoked member certificate is `cert:ISSUER:SERIAL` with none.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: hams_net_core_deprecation_entry_struct]
pub struct Entry {
    /// WireGuard public key, or `cert:ISSUER_SHA256:SERIAL`.
    pub key: String,
    /// Prefixes of the router, empty for a certificate.
    pub prefixes: Vec<String>,
}

/// What a document changed, for the platform to enforce: evict and block `added`, lift `removed`.
#[derive(Debug, Default, PartialEq, Eq)]
// [@ANCHOR: hams_net_core_deprecation_change_struct]
pub struct Change {
    /// Entries newly listed.
    pub added: Vec<Entry>,
    /// Entries no longer listed.
    pub removed: Vec<Entry>,
}

// [@ANCHOR: hams_net_core_deprecation_line_struct]
struct Line {
    full: bool,
    from: u64,
    body: String,
    sig: String,
}

/// The held list, its sequence number and the signed chain to hand to neighbours.
// [@ANCHOR: hams_net_core_deprecation_list_struct]
pub struct DeprecationList {
    key: Vec<u8>,
    keynum: Vec<u8>,
    seq: u64,
    entries: BTreeMap<String, Entry>,
    chain: Vec<Line>,
    log: Vec<String>,
}

// [@ANCHOR: hams_net_core_deprecation_entries_of]
/// The listed entries of a document's `entries` or `add` array (a revoked member certificate becomes `cert:ISSUER:SERIAL`).
fn entries_of(v: Option<&Value>) -> Vec<Entry> {
    let mut out = Vec::new();
    for e in v.and_then(|x| x.as_array()).into_iter().flatten() {
        let Some(key) = e.get("key").and_then(|k| k.as_str()) else {
            continue;
        };
        if e.get("type").and_then(|t| t.as_str()) == Some("revoked_member_cert") {
            let issuer = e
                .get("issuer_sha256")
                .and_then(|i| i.as_str())
                .unwrap_or("");
            let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
            if plain(key) && plain(issuer) {
                out.push(Entry {
                    key: format!("cert:{issuer}:{key}"),
                    prefixes: vec![],
                });
            }
            continue;
        }
        let prefixes = e
            .get("prefixes")
            .and_then(|p| p.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        out.push(Entry {
            key: key.to_string(),
            prefixes,
        });
    }
    out
}

impl DeprecationList {
    // [@ANCHOR: hams_net_core_deprecation_new]
    /// An empty list that trusts the usign public key line (`base64("Ed" + 8-byte key number + 32-byte key)`), or `None` if it is not one.
    pub fn new(crypto: &dyn Crypto, public_key: &str) -> Option<Self> {
        let raw = crypto.base64_decode(public_key.trim())?;
        (raw.len() == 42 && raw.starts_with(b"Ed")).then(|| Self {
            keynum: raw[2..10].to_vec(),
            key: raw[10..].to_vec(),
            seq: 0,
            entries: BTreeMap::new(),
            chain: vec![],
            log: vec![],
        })
    }

    // [@ANCHOR: hams_net_core_deprecation_seq]
    /// The sequence number of the held list (0 when none).
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The listed entries.
    pub fn entries(&self) -> Vec<Entry> {
        self.entries.values().cloned().collect()
    }

    // [@ANCHOR: hams_net_core_deprecation_verified]
    /// The payload JSON when the usign-layout signature (key number and Ed25519) verifies.
    fn verified(&self, crypto: &dyn Crypto, body: &str, sig: &str) -> Option<Value> {
        let payload = crypto.base64_decode(body)?;
        let sig = crypto.base64_decode(sig)?;
        (sig.len() == 74 && sig.starts_with(b"Ed") && sig[2..10] == self.keynum[..])
            .then_some(())?;
        crypto
            .ed25519_verify(&self.key, &sig[10..], &payload)
            .ok()?
            .then_some(())?;
        serde_json::from_slice(&payload).ok()
    }

    // [@ANCHOR: hams_net_core_deprecation_apply]
    /// Apply the signed envelope (`body` and `sig` as base64), from hams.com or a neighbour. `None` when the signature is wrong or it does
    /// not line up (a full list older than the held one, a delta whose `from` is not the held number: replay, gap, out of order); the
    /// platform may ask hams.com for the full list, but a router behind only by deltas catches up from any neighbour.
    pub fn apply(&mut self, crypto: &dyn Crypto, body: &str, sig: &str) -> Option<Change> {
        let doc = self.verified(crypto, body, sig)?;
        let seq = doc.get("seq")?.as_u64()?;
        if seq < self.seq && doc.get("kind")?.as_str()? == "full" {
            // HAM-0025 section 4: the router keeps its last good list and logs the refusal
            if self.log.len() >= MAX_LOG_LINES {
                self.log.remove(0);
            }
            self.log.push(format!(
                "deprecation list: refused a signed full list with seq {seq} lower than the held seq {}; keeping the held list",
                self.seq
            ));
        }
        let (full, from, next) = match doc.get("kind")?.as_str()? {
            "full" if seq >= self.seq => (true, 0, entries_of(doc.get("entries"))),
            "delta" => {
                let from = doc.get("from")?.as_u64()?;
                if from != self.seq || seq <= from {
                    return None;
                }
                let removes: Vec<&str> = doc
                    .get("remove")
                    .and_then(|r| r.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                    .unwrap_or_default();
                let added = entries_of(doc.get("add"));
                let mut next: Vec<Entry> = self
                    .entries
                    .values()
                    // a removal names the entry's whole key: a WireGuard key, or `cert:ISSUER:SERIAL` (a bare serial would
                    // also clear another issuer's certificate with the same serial)
                    .filter(|e| {
                        !removes.contains(&e.key.as_str()) && !added.iter().any(|a| a.key == e.key)
                    })
                    .cloned()
                    .collect();
                next.extend(added);
                (false, from, next)
            }
            _ => return None,
        };
        let mut change = Change::default();
        for e in &next {
            if !self.entries.contains_key(&e.key) {
                change.added.push(e.clone());
            }
        }
        for (k, e) in &self.entries {
            if !next.iter().any(|n| &n.key == k) {
                change.removed.push(e.clone());
            }
        }
        self.entries = next.into_iter().map(|e| (e.key.clone(), e)).collect();
        self.seq = seq;
        if full {
            self.chain.clear();
        }
        self.chain.push(Line {
            full,
            from,
            body: body.to_string(),
            sig: sig.to_string(),
        });
        Some(change)
    }

    // [@ANCHOR: hams_net_core_deprecation_take_log]
    /// The log lines `apply` has produced since the last call (a refused lower full list); the platform writes them to its log.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    // [@ANCHOR: hams_net_core_deprecation_gossip_request]
    /// The one line a router sends a neighbour: `HAMS-GOSSIP <held seq>`.
    pub fn gossip_request(&self) -> String {
        format!("HAMS-GOSSIP {}\n", self.seq)
    }

    // [@ANCHOR: hams_net_core_deprecation_gossip_reply]
    /// The answer to a neighbour's request line: the stored chain of signed documents (the last full list and the deltas after it,
    /// `full|delta FROM BODY SIG` per line) when the held list is newer than theirs, else nothing. Anything that is not a request is
    /// answered with nothing. This is the document layer only: the UDP transport (Android `GossipServer`, `hams-node-status serve`) must first see a
    /// `HAMS-COOKIE` for the requester's address, so a spoofed request never reaches this reply. A neighbour whose number is in the chain is sent only the deltas after it. Only documents hams.com signed are ever sent.
    pub fn gossip_reply(&self, request: &str) -> String {
        let mut words = request.split_whitespace();
        let theirs = match (
            words.next(),
            words.next().map(str::parse::<u64>),
            words.next(),
        ) {
            (Some("HAMS-GOSSIP"), Some(Ok(n)), None) => n,
            _ => return String::new(),
        };
        if self.seq <= theirs {
            return String::new();
        }
        // The chain is the last full list and the deltas after it, all signed by hams.com (which issues a new full list when a
        // router is far behind), so it cannot be trimmed here without breaking it: a delta cannot be applied without the one
        // before it, and a node cannot sign a replacement full list. A neighbour holding a number the chain passes through gets
        // only what follows it; any other neighbour (including one at 0) gets the chain from its full list. A reply is cut at
        // `MAX_LINES`, and the neighbour's next request (its new number) continues from there.
        let start = self
            .chain
            .iter()
            .position(|l| !l.full && l.from == theirs)
            .unwrap_or(0);
        let mut out = String::new();
        for l in self.chain[start..].iter().take(MAX_LINES) {
            let kind = if l.full { "full" } else { "delta" };
            let line = format!("{kind} {} {} {}\n", l.from, l.body, l.sig);
            if !out.is_empty() && out.len() + line.len() > REPLY_BYTES {
                break;
            }
            out.push_str(&line);
        }
        out
    }

    // [@ANCHOR: hams_net_core_deprecation_accept_gossip]
    /// Apply a neighbour's reply line by line with the same rules as a document from hams.com; lines that do not verify or do not line up
    /// are skipped (never an error, never a change). Returns what the accepted ones changed.
    pub fn accept_gossip(&mut self, crypto: &dyn Crypto, reply: &str) -> Vec<Change> {
        let mut changes = Vec::new();
        let reply = reply.get(..MAX_BYTES.min(reply.len())).unwrap_or("");
        for line in reply.lines().take(MAX_LINES) {
            let mut f = line.split(' ');
            if !matches!(f.next(), Some("full" | "delta")) || f.next().is_none() {
                continue;
            }
            let (Some(body), Some(sig), None) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            let b64 = |s: &str| {
                s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
            };
            if !b64(body) || !b64(sig) {
                continue;
            }
            let before = self.seq;
            if let Some(c) = self.apply(crypto, body, sig) {
                if self.seq > before {
                    changes.push(c);
                }
            }
        }
        changes
    }
}
