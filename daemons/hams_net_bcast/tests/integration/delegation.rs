#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Which delegation entitles a prefix: anchor-approved accepted, RPKI over anchor, deeper over shallower, equal claims refused.
use hams_net_bcast::delegation::*;
use hams_net_bcast::routing::Prefix;

fn p(s: &str) -> Prefix {
    Prefix::parse(s).unwrap()
}

fn d(prefix: &str, issuer: &str, proof: Proof) -> Delegation {
    Delegation {
        prefix: p(prefix),
        issuer: issuer.into(),
        proof,
    }
}

// Tests [@ANCHOR: hams_net_delegation_resolve]
// Tests [@ANCHOR: hams_net_delegation]
#[test]
fn an_anchor_approved_delegation_entitles_a_prefix_inside_it() {
    let ds = [d("44.0.0.0/9", "ardc", Proof::Anchor)];
    assert_eq!(entitled(&ds, &p("44.1.0.0/16")), Entitled::By(&ds[0]));
    assert_eq!(entitled(&ds, &p("45.0.0.0/16")), Entitled::Uncovered);
}

// Tests [@ANCHOR: hams_net_delegation_proof]
// Tests [@ANCHOR: hams_net_delegation_proof_rank]
#[test]
fn rpki_beats_an_anchor_approval_for_the_same_space() {
    let ds = [
        d("2001:db8::/32", "club", Proof::Anchor),
        d("2001:db8::/32", "isp", Proof::Rpki { depth: 1 }),
    ];
    assert_eq!(entitled(&ds, &p("2001:db8:1::/48")), Entitled::By(&ds[1]));
}

// Tests [@ANCHOR: hams_net_delegation_entitled]
#[test]
fn a_deeper_proof_wins_its_sub_block_and_the_parent_keeps_the_rest() {
    let ds = [
        d("2001:db8::/32", "parent", Proof::Rpki { depth: 1 }),
        d("2001:db8:100::/40", "child", Proof::Rpki { depth: 2 }),
    ];
    assert_eq!(
        entitled(&ds, &p("2001:db8:100:10::/60")),
        Entitled::By(&ds[1])
    );
    assert_eq!(entitled(&ds, &p("2001:db8:200::/56")), Entitled::By(&ds[0]));
}

#[test]
fn equal_claims_of_different_issuers_refuse_the_overlap_and_only_it() {
    let ds = [
        d("2001:db8::/32", "one", Proof::Anchor),
        d("2001:db8:100::/40", "two", Proof::Anchor),
    ];
    assert_eq!(entitled(&ds, &p("2001:db8:100::/56")), Entitled::Refused);
    assert_eq!(entitled(&ds, &p("2001:db8:900::/56")), Entitled::By(&ds[0]));
    let rpki = [
        d("44.0.0.0/9", "a", Proof::Rpki { depth: 2 }),
        d("44.0.0.0/9", "b", Proof::Rpki { depth: 2 }),
    ];
    assert_eq!(entitled(&rpki, &p("44.2.0.0/16")), Entitled::Refused);
}

#[test]
fn one_issuer_with_two_blocks_is_no_conflict_and_the_family_must_match() {
    let ds = [
        d("2001:db8::/32", "one", Proof::Anchor),
        d("2001:db8:100::/40", "one", Proof::Anchor),
    ];
    assert_eq!(entitled(&ds, &p("2001:db8:100::/56")), Entitled::By(&ds[1]));
    assert_eq!(entitled(&ds, &p("44.0.0.0/9")), Entitled::Uncovered);
}
