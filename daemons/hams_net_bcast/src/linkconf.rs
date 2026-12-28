//! The configuration file of `hams_node_linkstate`: one setting per line, `#` starts a comment.
//!
//! ```text
//! me K6BP
//! bind 0.0.0.0:8444                           # optional; the default
//! hubs /etc/hams-node/hamlink-hubs          # the hub list shipped in the package (bootstrap)
//! roots /etc/hams-ssh/anchors.pem              # pinned roots; may be given more than once
//! crls /etc/hams-ssh/crl.pem
//! certs /etc/hams-ssh/intermediates.pem        # intermediate CA certificates (a signer's own certificate arrives in its messages); may be given more than once
//! issuer_keys /etc/hams-node/relay_issuer_keys   # relay issuer public keys, 130 hex digits per line
//! interest /var/lib/hams-node/linkstate/interest # member /60s to install, one per line (optional)
//! metric 50
//! shadow on                                    # compute and compare with BIRD's routes (logged), install nothing (optional)
//! attached K6BP                                # the hub this router peers with: neighbours that are not hubs must present a hub-issued router certificate (optional)
//! hub_revoked_out /var/lib/hams-node/linkstate/hub-revoked  # where the attached hub's hamlink-hub-revoked file is written for hams-ssh-certs (optional)
//! delegation /etc/hams-node/44net.delegation   # another holder's block (see `delegation_proof`); may be given more than once (optional)
//! present /etc/hams-node/router-chain.pem      # this router's own hub-issued certificate, then its hub certificate (optional)
//! publish 127.0.0.1:7375                       # a hub's own publish endpoint for hams_hub_grants / hams_hub_issue (loopback only, optional)
//! neighbour K7XYZ 192.0.2.1 wg0 fe80::2     # the port, when written, follows the address; default 8444
//! block 2001:db8:100::/56                     # with `key` and `chain`: publish this hub's own routing file (optional)
//! key /etc/hams-node/member.key               # the hub operator's member certificate key, P-256, PKCS#8 PEM
//! chain /etc/hams-node/member-chain.pem       # that certificate, then its CAs
//! link K7XYZ rf 10                            # a link listed in the routing file while the neighbour is heard: rf|tunnel, cost (default 10|100); a neighbour not listed as tunnel is treated as RF
//! ```

use crate::daemon::Neighbour;
use crate::iproute::{Hop, METRIC};
use crate::routing::{LinkKind, Prefix};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

/// The UDP port of reliable-broadcast gossip on every link (Bruce 2026-12-09: one port, no separate Internet mode).
pub const GOSSIP_PORT: u16 = 8444;

/// `ip:port`, `[ip6]:port`, or a bare address (then [`GOSSIP_PORT`]).
fn socket_addr(s: &str) -> Option<SocketAddr> {
    s.parse().ok().or_else(|| {
        s.parse::<IpAddr>()
            .ok()
            .map(|ip| SocketAddr::new(ip, GOSSIP_PORT))
    })
}

// [@ANCHOR: hams_net_linkconf_own]
/// What a hub needs to publish its own routing file.
#[derive(Debug)]
pub struct Own {
    /// The hub's block, as the hub list gives it.
    pub block: Prefix,
    /// The member certificate key (PKCS#8 PEM).
    pub key: PathBuf,
    /// The certificate and its CAs (PEM, leaf first).
    pub chain: PathBuf,
    /// The links to list while up: neighbour, kind, cost.
    pub links: Vec<(String, LinkKind, u32)>,
}

// [@ANCHOR: hams_net_linkconf]
/// The settings.
#[derive(Debug)]
pub struct Config {
    /// This hub's callsign.
    pub me: String,
    /// UDP address to listen on.
    pub bind: SocketAddr,
    /// File with the package's hub list.
    pub hubs: PathBuf,
    /// PEM files of pinned roots.
    pub roots: Vec<PathBuf>,
    /// PEM file of CRLs.
    pub crls: PathBuf,
    /// PEM files of intermediate CA certificates on hand (a signer's own certificate arrives in its messages).
    pub certs: Vec<PathBuf>,
    /// File of relay issuer keys.
    pub issuer_keys: PathBuf,
    /// File of member /60s to install, if any.
    pub interest: Option<PathBuf>,
    /// Delegation record files, re-read once a minute.
    pub delegations: Vec<PathBuf>,
    /// The hub this router peers with; set, every neighbour that is not a hub of the list must present a hub-issued router certificate.
    pub attached: Option<String>,
    /// File the attached hub's `hamlink-hub-revoked` list is written to when it changes (read by hams-ssh-certs).
    pub hub_revoked_out: Option<PathBuf>,
    /// PEM file: this router's own hub-issued certificate, then its hub certificate; presented to the neighbours.
    pub present: Option<PathBuf>,
    /// Loopback address of the hub operator's publish endpoint ([`crate::local_publish`]).
    pub publish: Option<SocketAddr>,
    /// Shadow run: compare the computed routes with BIRD's and install none of them.
    pub shadow: bool,
    /// Route metric.
    pub metric: u32,
    /// Neighbours in file order (their number is their peer id).
    pub neighbours: Vec<Neighbour>,
    /// How to reach each neighbour, by callsign.
    pub hops: HashMap<String, Hop>,
    /// Neighbours (by position) reached over RF: every one without a `link CALL tunnel` line. No `key:` channel is sent to them.
    pub rf: Vec<usize>,
    /// Publishing of the hub's own routing file (`key` set).
    pub own: Option<Own>,
}

// [@ANCHOR: hams_net_linkconf_parse]
/// Read the file; the first bad line (1-based) and why is the error. Required: `me`, `hubs`, `crls`, `issuer_keys`, at least one
/// `roots`, at least one `certs` (these two may repeat) and at least one neighbour.
pub fn parse(text: &str) -> Result<Config, String> {
    let mut kv: HashMap<&str, &str> = HashMap::new();
    let (mut roots, mut certs): (Vec<PathBuf>, Vec<PathBuf>) = (Vec::new(), Vec::new());
    let (mut neighbours, mut hops) = (Vec::new(), HashMap::new());
    let mut links: Vec<(String, LinkKind, u32)> = Vec::new();
    let mut delegations: Vec<PathBuf> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let bad = |why: &str| format!("line {}: {why}", i + 1);
        let t: Vec<&str> = line.split_whitespace().collect();
        match t.as_slice() {
            ["neighbour", call, addr, dev, rest @ ..] if rest.len() <= 1 => {
                let addr = socket_addr(addr).ok_or_else(|| bad("bad neighbour address"))?;
                let via = match rest {
                    [v] => Some(v.parse().map_err(|_| bad("bad gateway address"))?),
                    _ => None,
                };
                let call = call.to_ascii_uppercase();
                hops.insert(
                    call.clone(),
                    Hop {
                        dev: dev.to_string(),
                        via,
                    },
                );
                neighbours.push(Neighbour { call, addr });
            }
            ["link", call, kind, cost @ ..] if cost.len() <= 1 => {
                let (kind, default) = match *kind {
                    "rf" => (LinkKind::Rf, 10),
                    "tunnel" => (LinkKind::Tunnel, 100),
                    _ => return Err(bad("a link is rf or tunnel")),
                };
                let cost = match cost {
                    [c] => c.parse().map_err(|_| bad("bad link cost"))?,
                    _ => default,
                };
                links.push((call.to_ascii_uppercase(), kind, cost));
            }
            ["roots", v] => roots.push((*v).into()),
            ["certs", v] => certs.push((*v).into()),
            ["delegation", v] => delegations.push((*v).into()),
            [k @ ("me" | "bind" | "hubs" | "crls" | "issuer_keys" | "interest" | "metric"
            | "attached" | "shadow" | "present" | "hub_revoked_out" | "publish" | "block"
            | "key" | "chain"), v] => {
                if kv.insert(k, v).is_some() {
                    return Err(bad("setting given twice"));
                }
            }
            _ => return Err(bad("not a setting")),
        }
    }
    let need = |k: &str| kv.get(k).copied().ok_or(format!("missing setting {k}"));
    if neighbours.is_empty() {
        return Err("no neighbour".into());
    }
    if roots.is_empty() || certs.is_empty() {
        return Err(format!(
            "missing setting {}",
            if roots.is_empty() { "roots" } else { "certs" }
        ));
    }
    if let Some((c, ..)) = links.iter().find(|l| !hops.contains_key(&l.0)) {
        return Err(format!("link {c} is not a neighbour"));
    }
    let rf = (0..neighbours.len())
        .filter(|&i| {
            !links
                .iter()
                .any(|l| l.1 == LinkKind::Tunnel && l.0 == neighbours[i].call)
        })
        .collect();
    let own = match kv.get("key") {
        Some(key) => Some(Own {
            block: Prefix::parse(need("block")?).ok_or("block is not a prefix")?,
            key: (*key).into(),
            chain: need("chain")?.into(),
            links,
        }),
        None if kv.contains_key("block") || kv.contains_key("chain") => {
            return Err("block and chain need key".into())
        }
        None => None,
    };
    Ok(Config {
        me: need("me")?.to_ascii_uppercase(),
        bind: match kv.get("bind") {
            Some(b) => socket_addr(b).ok_or("bad bind address")?,
            None => SocketAddr::new([0, 0, 0, 0].into(), GOSSIP_PORT),
        },
        hubs: need("hubs")?.into(),
        roots,
        crls: need("crls")?.into(),
        certs,
        issuer_keys: need("issuer_keys")?.into(),
        interest: kv.get("interest").map(|v| (*v).into()),
        delegations,
        attached: kv.get("attached").map(|v| v.to_ascii_uppercase()),
        hub_revoked_out: kv.get("hub_revoked_out").map(|v| (*v).into()),
        present: kv.get("present").map(|v| (*v).into()),
        publish: match kv.get("publish") {
            Some(a) => Some(
                a.parse::<SocketAddr>()
                    .ok()
                    .filter(|a| a.ip().is_loopback())
                    .ok_or("publish must be a loopback address and port")?,
            ),
            None => None,
        },
        shadow: match kv.get("shadow").copied() {
            None | Some("off") => false,
            Some("on") => true,
            Some(_) => return Err("shadow is on or off".into()),
        },
        metric: match kv.get("metric") {
            Some(m) => m.parse().map_err(|_| "bad metric".to_string())?,
            None => METRIC,
        },
        neighbours,
        hops,
        rf,
        own,
    })
}

// [@ANCHOR: hams_net_linkconf_issuer_keys]
/// Relay issuer keys: 130 hex digits (65 SEC1 bytes) per line; blank lines and `#` comments are skipped, a bad line is an error.
pub fn issuer_keys(text: &str) -> Result<Vec<[u8; 65]>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let l = raw.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        let bytes: Option<Vec<u8>> = (l.len() == 130 && l.is_ascii())
            .then(|| {
                (0..130)
                    .step_by(2)
                    .map(|j| u8::from_str_radix(&l[j..j + 2], 16).ok())
                    .collect()
            })
            .flatten();
        let key: [u8; 65] = bytes
            .and_then(|b| b.try_into().ok())
            .ok_or(format!("line {}: not 130 hex digits", i + 1))?;
        out.push(key);
    }
    Ok(out)
}

// [@ANCHOR: hams_net_linkconf_interest]
/// The interest file: one member /60 per line; a bad line is an error.
pub fn interest(text: &str) -> Result<std::collections::BTreeSet<crate::routing::Prefix>, String> {
    let mut out = std::collections::BTreeSet::new();
    for (i, raw) in text.lines().enumerate() {
        let l = raw.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        out.insert(
            crate::routing::Prefix::parse(l).ok_or(format!("line {}: not a prefix", i + 1))?,
        );
    }
    Ok(out)
}
