// SPDX-License-Identifier: AGPL-3.0-or-later
//! Text files other nodes and hubs supply: routing file (with `attach` chains), hub list, grant list, hub-revoked list, hosts file,
//! link configuration. Nothing panics; what parses re-parses from its canonical form.
#![no_main]
use hams_net_bcast::hub_cert::parse_hub_revoked;
use hams_net_bcast::routing::{
    canonical, canonical_grant_list, canonical_hub_list, parse, parse_grant_list, parse_hub_list,
};
use hams_net_bcast::{hosts, linkconf};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(f) = parse(data) {
        assert!(parse(&canonical(&f)).is_ok());
    }
    if let Ok(l) = parse_hub_list(data) {
        assert!(parse_hub_list(&canonical_hub_list(&l)).is_ok());
    }
    if let Ok(g) = parse_grant_list(data) {
        assert_eq!(parse_grant_list(&canonical_grant_list(&g)).ok(), Some(g));
    }
    let _ = parse_hub_revoked(data);
    let _ = hosts::parse(data, Some("W1AW"));
    let _ = hosts::parse(data, None);
    if let Ok(t) = std::str::from_utf8(data) {
        let _ = linkconf::parse(t);
        let _ = linkconf::issuer_keys(t);
        let _ = linkconf::interest(t);
    }
});
