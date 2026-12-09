//! Hub-issued router certificates (HAM-0026 sections 4 and 6): the rule a router applies before it accepts one, and the
//! `hamlink-hub-revoked` channel. Pure, like the rest of the crate: the caller reads the X.509 facts out of the certificates, verifies
//! the chain (hub certificate to the pinned Relay Root, router certificate under the hub certificate's key) and the CRLs, and passes the
//! results in; this module decides.

use crate::routing::{attach_covered, lines, valid_call, Grants, HubList, ParseError, Prefix};
use crate::{channel_id, sha256, signing_bytes, Message, FORMAT_WHOLE};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use std::collections::BTreeSet;
use std::net::IpAddr;

/// The first line of a hub revocation list.
pub const HUB_REVOKED_HEADER: &str = "hamlink-hub-revoked 1";

// [@ANCHOR: hams_net_hub_cert_revoked_parse]
/// Read `(hub callsign, "hamlink-hub-revoked")`: the format line, then one `revoked <serial, lower-case hex>` line per withdrawn router
/// certificate. A bad line refuses the whole list (a router keeps the last good one).
pub fn parse_hub_revoked(bytes: &[u8]) -> Result<BTreeSet<String>, ParseError> {
    let all = lines(bytes)?;
    if all.first().map(|(_, h)| *h) != Some(HUB_REVOKED_HEADER) {
        return Err(ParseError {
            line: 1,
            reason: "first line is not the hub revocation format line",
        });
    }
    let mut out = BTreeSet::new();
    for (n, line) in all.into_iter().skip(1) {
        match line.split(' ').collect::<Vec<_>>().as_slice() {
            ["revoked", serial]
                if !serial.is_empty()
                    && serial
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
            {
                out.insert(serial.to_string());
            }
            _ => {
                return Err(ParseError {
                    line: n,
                    reason: "not a `revoked <lower-case hex serial>` line",
                })
            }
        }
    }
    Ok(out)
}

// [@ANCHOR: hams_net_hub_cert_revoked_canonical]
/// The canonical list: the format line, then the sorted serials, LF; no revocation is the format line alone.
pub fn canonical_hub_revoked(serials: &BTreeSet<String>) -> Vec<u8> {
    let mut out = format!("{HUB_REVOKED_HEADER}\n");
    for s in serials {
        out.push_str(&format!("revoked {s}\n"));
    }
    out.into_bytes()
}

// [@ANCHOR: hams_net_hub_cert_hub_time]
/// The hub's clock for a router with no reliable one: the `issued_at` of the hub's latest message (Bruce, 2026-12-09).
pub fn hub_time(messages: &[Message], hub: &str) -> Option<u64> {
    messages
        .iter()
        .filter(|m| m.pub_call == hub)
        .map(|m| m.issued_at)
        .max()
}

// [@ANCHOR: hams_net_hub_cert_issued]
/// What the caller read and verified from a hub-issued router certificate and the hub certificate above it.
#[derive(Clone, Debug)]
pub struct HubIssued {
    /// Callsign in the router certificate's Subject.
    pub operator: String,
    /// Router certificate serial, lower-case hex.
    pub router_serial: String,
    /// Hub callsign in the router certificate's hub-callsign extension.
    pub router_hub: String,
    /// Router certificate `notBefore`, Unix seconds.
    pub router_not_before: u64,
    /// Router certificate `notAfter`, Unix seconds.
    pub router_not_after: u64,
    /// Hub certificate serial, lower-case hex.
    pub hub_serial: String,
    /// Hub callsign in the hub certificate's hub-callsign extension.
    pub hub_names: String,
    /// The hub certificate's policy allows issuing router certificates (policy .2.5).
    pub hub_policy_issues: bool,
    /// The caller verified: hub certificate chains to the pinned Relay Root, router certificate verifies under the hub certificate's key.
    pub chain_ok: bool,
    /// The operator's /60 (the router's address block).
    pub member: Prefix,
}

// [@ANCHOR: hams_net_hub_cert_context]
/// What the router knows. A list it does not hold is `None`, and `None` refuses nothing.
pub struct Context<'a> {
    /// The hub the router peers with (its upstream, or the hub that carries it in its routing file).
    pub attached_hub: &'a str,
    /// The hub list the router holds.
    pub list: &'a HubList,
    /// The grant lists the router holds.
    pub grants: &'a Grants,
    /// The hub's `hamlink-hub-revoked` list.
    pub hub_revoked: Option<&'a BTreeSet<String>>,
    /// Serials on the hams.com CRL of the issuer of hub certificates (`hams.com/crl-relay`).
    pub relay_revoked: Option<&'a BTreeSet<String>>,
    /// The hub's time, see [`hub_time`].
    pub hub_time: u64,
}

// [@ANCHOR: hams_net_hub_cert_refusal]
/// Why a hub-issued router certificate is not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The router is not attached to the hub the certificate names.
    NotAttached,
    /// The hub certificate's hub-callsign extension is not the hub the router certificate names.
    HubMismatch,
    /// The hub certificate's policy does not allow issuing.
    HubMayNotIssue,
    /// The chain or the router certificate's signature did not verify.
    ChainFailed,
    /// The hub is not in the hub list.
    HubNotListed,
    /// No grant for the operator's /60 on the lists the router holds.
    NoGrant,
    /// Not inside the router certificate's validity at the hub's time.
    NotValidAtHubTime,
    /// The router certificate is on the hub's revocation list.
    RouterRevoked,
    /// The hub certificate is on the hams.com CRL: everything the hub issued is refused.
    HubCertRevoked,
}

// [@ANCHOR: hams_net_hub_cert_accept]
/// A router accepts a hub-issued router certificate only when it is attached to that hub, the hub certificate may issue and names the
/// same hub, both certificates verified, the hub is listed and granted the operator's /60, the certificate is valid at the hub's time,
/// and neither certificate is on a list the router holds.
pub fn accept_hub_issued(c: &Context, r: &HubIssued) -> Result<(), Refusal> {
    if !valid_call(&r.operator) || r.router_hub != c.attached_hub {
        return Err(Refusal::NotAttached);
    }
    if r.hub_names != r.router_hub {
        return Err(Refusal::HubMismatch);
    }
    if !r.hub_policy_issues {
        return Err(Refusal::HubMayNotIssue);
    }
    if !r.chain_ok {
        return Err(Refusal::ChainFailed);
    }
    if !c.list.hubs.iter().any(|(h, _)| *h == r.router_hub) {
        return Err(Refusal::HubNotListed);
    }
    if !attach_covered(c.list, c.grants, &r.router_hub, &r.member) {
        return Err(Refusal::NoGrant);
    }
    if c.hub_time < r.router_not_before || c.hub_time > r.router_not_after {
        return Err(Refusal::NotValidAtHubTime);
    }
    if c.relay_revoked.is_some_and(|l| l.contains(&r.hub_serial)) {
        return Err(Refusal::HubCertRevoked);
    }
    if c.hub_revoked.is_some_and(|l| l.contains(&r.router_serial)) {
        return Err(Refusal::RouterRevoked);
    }
    Ok(())
}

/// The channel name of a hub's revocation list, under the hub operator's callsign (HAM-0026 section 3).
pub const HUB_REVOKED_CHANNEL: &str = "hamlink-hub-revoked";

// [@ANCHOR: hams_net_hub_cert_sign_revoked_head]
/// The signed head (empty payload) that publishes a hub's revocation list on `(hub, "hamlink-hub-revoked")`, signed with the hub
/// operator's member certificate key like the grant list; `fingerprint` is that certificate's.
pub fn sign_revoked_head(
    key: &SigningKey,
    fingerprint: [u8; 32],
    hub: &str,
    seq: u64,
    issued_at: u64,
    list: &[u8],
) -> Message {
    let mut m = Message {
        channel: channel_id(hub, HUB_REVOKED_CHANNEL),
        namespace: hub.into(),
        name: HUB_REVOKED_CHANNEL.into(),
        seq,
        issued_at,
        pub_call: hub.into(),
        file_sha256: sha256(list),
        delta_format: FORMAT_WHOLE,
        cert_fingerprint: fingerprint,
        payload: vec![],
        signature: vec![],
        chain: Vec::new(),
    };
    let sig: Signature = key.sign(&signing_bytes(&m));
    m.signature = sig.to_der().as_bytes().to_vec();
    m
}

// [@ANCHOR: hams_net_hub_cert_allocate_60]
/// The lowest /60 inside the hub's own `block` (an IPv6 /48 to /60) that no grant on the list holds; `None` when the block is full.
pub fn allocate_60(granted: &BTreeSet<(String, Prefix, u64)>, block: &Prefix) -> Option<Prefix> {
    let IpAddr::V6(base) = block.addr else {
        return None;
    };
    if !(48..=60).contains(&block.len) {
        return None;
    }
    (0..1u128 << (60 - block.len)).find_map(|n| {
        let p = Prefix {
            addr: IpAddr::V6((u128::from(base) + (n << 68)).into()),
            len: 60,
        };
        (!granted.iter().any(|(_, g, _)| *g == p)).then_some(p)
    })
}
