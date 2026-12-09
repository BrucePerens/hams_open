//! Hub-issued router certificates (HAM-0026 sections 4 and 6): the acceptance rule and the `hamlink-hub-revoked` channel.
#![allow(clippy::unwrap_used)]
use hams_net_bcast::hub_cert::*;
use hams_net_bcast::routing::*;
use std::collections::BTreeSet;

fn p(s: &str) -> Prefix {
    Prefix::parse(s).unwrap()
}

const HUBS: &str =
    "hamlink-hubs 1\nhub K6BP 2001:db8:ab00:4000::/56\nhub N0CALL 2001:db8:ab00:5000::/56\n";
const MEMBER: &str = "2001:db8:ab00:4010::/60";

fn grants() -> Grants {
    let mut g = Grants::default();
    g.hub.entry("K6BP".into()).or_default().insert(p(MEMBER));
    g
}

fn cert() -> HubIssued {
    HubIssued {
        operator: "KJ6NEW".into(),
        router_serial: "ab12".into(),
        router_hub: "K6BP".into(),
        router_not_before: 1_000,
        router_not_after: 1_000 + 90 * 86_400,
        hub_serial: "cd34".into(),
        hub_names: "K6BP".into(),
        hub_policy_issues: true,
        chain_ok: true,
        member: p(MEMBER),
    }
}

struct World {
    list: HubList,
    grants: Grants,
    hub_revoked: Option<BTreeSet<String>>,
    relay_revoked: Option<BTreeSet<String>>,
}

fn world() -> World {
    World {
        list: parse_hub_list(HUBS.as_bytes()).unwrap(),
        grants: grants(),
        hub_revoked: None,
        relay_revoked: None,
    }
}

fn check(w: &World, attached: &str, now: u64, c: &HubIssued) -> Result<(), Refusal> {
    accept_hub_issued(
        &Context {
            attached_hub: attached,
            list: &w.list,
            grants: &w.grants,
            hub_revoked: w.hub_revoked.as_ref(),
            relay_revoked: w.relay_revoked.as_ref(),
            hub_time: now,
        },
        c,
    )
}

// Tests [@ANCHOR: hams_net_hub_cert_accept]
// Tests [@ANCHOR: hams_net_hub_cert_issued]
// Tests [@ANCHOR: hams_net_hub_cert_context]
// Tests [@ANCHOR: hams_net_hub_cert_refusal]
#[test]
fn a_router_attached_to_the_hub_accepts_its_certificate_and_no_other_router_does() {
    let w = world();
    assert_eq!(check(&w, "K6BP", 2_000, &cert()), Ok(()));
    // attached to another hub (even one in the hub list): refused for station purposes
    assert_eq!(
        check(&w, "N0CALL", 2_000, &cert()),
        Err(Refusal::NotAttached)
    );
    // the certificate names one hub, the hub certificate another
    let mut c = cert();
    c.hub_names = "N0CALL".into();
    assert_eq!(check(&w, "K6BP", 2_000, &c), Err(Refusal::HubMismatch));
    // a hub certificate whose policy does not allow issuing, or a chain that does not verify
    let mut c = cert();
    c.hub_policy_issues = false;
    assert_eq!(check(&w, "K6BP", 2_000, &c), Err(Refusal::HubMayNotIssue));
    let mut c = cert();
    c.chain_ok = false;
    assert_eq!(check(&w, "K6BP", 2_000, &c), Err(Refusal::ChainFailed));
}

// Tests [@ANCHOR: hams_net_hub_cert_accept]
#[test]
fn the_hub_must_be_listed_and_must_have_granted_the_operators_60() {
    let mut w = world();
    w.grants.hub.clear();
    assert_eq!(check(&w, "K6BP", 2_000, &cert()), Err(Refusal::NoGrant));
    let mut w = world();
    w.list.hubs.retain(|(c, _)| c != "K6BP");
    assert_eq!(
        check(&w, "K6BP", 2_000, &cert()),
        Err(Refusal::HubNotListed)
    );
}

// Tests [@ANCHOR: hams_net_hub_cert_accept]
#[test]
fn validity_is_judged_at_the_hubs_time() {
    let w = world();
    let c = cert();
    assert_eq!(
        check(&w, "K6BP", c.router_not_before - 1, &c),
        Err(Refusal::NotValidAtHubTime)
    );
    assert_eq!(check(&w, "K6BP", c.router_not_after, &c), Ok(()));
    assert_eq!(
        check(&w, "K6BP", c.router_not_after + 1, &c),
        Err(Refusal::NotValidAtHubTime)
    );
}

// Tests [@ANCHOR: hams_net_hub_cert_accept]
// Tests [@ANCHOR: hams_net_hub_cert_revoked_parse]
#[test]
fn a_listed_router_serial_is_refused_a_missing_list_accepts_and_revoking_the_hub_cert_cuts_all() {
    let mut w = world();
    // no list held for either: accepted (Bruce, 2026-12-09)
    assert_eq!(check(&w, "K6BP", 2_000, &cert()), Ok(()));
    // the hub's own list names the router certificate
    w.hub_revoked = Some(parse_hub_revoked(b"hamlink-hub-revoked 1\nrevoked ab12\n").unwrap());
    assert_eq!(
        check(&w, "K6BP", 2_000, &cert()),
        Err(Refusal::RouterRevoked)
    );
    // a list that does not name it
    w.hub_revoked = Some(parse_hub_revoked(b"hamlink-hub-revoked 1\nrevoked ff00\n").unwrap());
    assert_eq!(check(&w, "K6BP", 2_000, &cert()), Ok(()));
    // hams.com revoked the hub certificate: everything the hub issued is refused
    w.relay_revoked = Some(BTreeSet::from(["cd34".to_string()]));
    assert_eq!(
        check(&w, "K6BP", 2_000, &cert()),
        Err(Refusal::HubCertRevoked)
    );
    // a relay list that names other serials only
    w.relay_revoked = Some(BTreeSet::from(["0001".to_string()]));
    assert_eq!(check(&w, "K6BP", 2_000, &cert()), Ok(()));
}

// Tests [@ANCHOR: hams_net_hub_cert_revoked_parse]
// Tests [@ANCHOR: hams_net_hub_cert_revoked_canonical]
#[test]
fn the_hub_revoked_list_is_parsed_whole_or_refused_and_round_trips() {
    let l = parse_hub_revoked(b"hamlink-hub-revoked 1\nrevoked 0a\nrevoked ff00\n").unwrap();
    assert_eq!(l, BTreeSet::from(["0a".to_string(), "ff00".to_string()]));
    let out = canonical_hub_revoked(&l);
    assert_eq!(out, b"hamlink-hub-revoked 1\nrevoked 0a\nrevoked ff00\n");
    assert_eq!(parse_hub_revoked(&out).unwrap(), l);
    // no revocation is still a file
    assert_eq!(
        parse_hub_revoked(&canonical_hub_revoked(&BTreeSet::new())).unwrap(),
        BTreeSet::new()
    );
    // serials are lower-case hex, so the same serial has one spelling
    for bad in [
        "",
        "revoked 0a\n",
        "hamlink-hub-revoked 2\nrevoked 0a\n",
        "hamlink-hub-revoked 1\nrevoked 0A\n",
        "hamlink-hub-revoked 1\nrevoked zz\n",
        "hamlink-hub-revoked 1\nrevoked\n",
        "hamlink-hub-revoked 1\ngrant K6BP\n",
        "hamlink-hub-revoked 1\nrevoked 0a",
    ] {
        assert!(
            parse_hub_revoked(bad.as_bytes()).is_err(),
            "accepted {bad:?}"
        );
    }
}

// Tests [@ANCHOR: hams_net_hub_cert_hub_time]
#[test]
fn the_hubs_time_is_the_issued_at_of_its_latest_message() {
    let m = |call: &str, at: u64| hams_net_bcast::Message {
        channel: [0; 16],
        namespace: call.into(),
        name: "hamlink-grants".into(),
        seq: 1,
        issued_at: at,
        pub_call: call.into(),
        file_sha256: [0; 32],
        delta_format: 0,
        cert_fingerprint: [0; 32],
        payload: vec![],
        signature: vec![],
        chain: vec![],
    };
    let msgs = [m("K6BP", 500), m("N0CALL", 9_000), m("K6BP", 700)];
    assert_eq!(hub_time(&msgs, "K6BP"), Some(700));
    assert_eq!(hub_time(&msgs, "W1AW"), None);
}
