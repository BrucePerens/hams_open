//! Delegated address blocks (HAM-0024 section 8, proposal "Third-party address blocks"): which delegation entitles a prefix when
//! several valid ones cover it. A delegation is a prefix, the issuer whose lists may entitle hubs and members inside it, and the
//! proof the signer holds the block. Verifying the proof (an RPKI Signed Checklist chain against the shipped trust anchors, or a
//! trust anchor's signature) is the caller's job; this module only ranks delegations that already verified. Pure.

use crate::routing::Prefix;

// [@ANCHOR: hams_net_delegation_proof]
/// How the signer showed it holds the block. An RPKI-proven one outranks an anchor-approved one, and a deeper RPKI chain (the
/// holder the parent delegated down to) outranks a shallower one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    /// A trust anchor (hams.com by default, or one the operator added) signed "this key holds this prefix".
    Anchor,
    /// An RPKI chain of `depth` certificates below the trust anchor locator verified and its resources cover the prefix.
    Rpki {
        /// Certificates between the trust anchor and the signing end-entity certificate.
        depth: u8,
    },
}

impl Proof {
    // [@ANCHOR: hams_net_delegation_proof_rank]
    /// Ordering key, larger wins: RPKI before anchor, then the deeper chain.
    fn rank(&self) -> (u8, u8) {
        match self {
            Proof::Anchor => (0, 0),
            Proof::Rpki { depth } => (1, *depth),
        }
    }
}

// [@ANCHOR: hams_net_delegation]
/// A delegation that verified: `issuer` signs the entitlement list and member grants inside `prefix`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegation {
    /// The delegated block, IPv6 or IPv4.
    pub prefix: Prefix,
    /// The issuer named by the delegation (its key id or channel namespace).
    pub issuer: String,
    /// The proof that verified.
    pub proof: Proof,
}

// [@ANCHOR: hams_net_delegation_entitled]
/// What the delegations say about one prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum Entitled<'a> {
    /// The delegation whose issuer may entitle the prefix.
    By(&'a Delegation),
    /// Two equal claims by different issuers: refused for the overlap, never picked (the caller logs it).
    Refused,
    /// No delegation covers the prefix.
    Uncovered,
}

// [@ANCHOR: hams_net_delegation_resolve]
/// Which delegation entitles `prefix`. Of the delegations that cover it, the best proof wins (RPKI over anchor, a deeper RPKI chain
/// over a shallower one, so a parent never overrides the child it delegated to); equal best proofs held by different issuers
/// refuse the prefix. Two delegations of one issuer never conflict; the more specific block is returned.
pub fn entitled<'a>(delegations: &'a [Delegation], prefix: &Prefix) -> Entitled<'a> {
    let mut best: Vec<&Delegation> = Vec::new();
    for d in delegations.iter().filter(|d| d.prefix.covers(prefix)) {
        match best.first().map(|b| b.proof.rank()) {
            Some(r) if d.proof.rank() < r => {}
            Some(r) if d.proof.rank() == r => best.push(d),
            _ => best = vec![d],
        }
    }
    let Some(first) = best.first() else {
        return Entitled::Uncovered;
    };
    if best.iter().any(|d| d.issuer != first.issuer) {
        return Entitled::Refused;
    }
    // the same issuer: the most specific block is the one it delegated down to
    Entitled::By(
        best.iter()
            .max_by_key(|d| d.prefix.len)
            .copied()
            .unwrap_or(first),
    )
}
