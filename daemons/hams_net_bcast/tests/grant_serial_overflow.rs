// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Tests [@ANCHOR: hams_net_routing_grant_add]: a grant list may hold the largest `u64` serial.
use hams_net_bcast::routing::*;

/// A published list may hold any `u64` serial; adding to it must refuse or succeed, never overflow.
#[test]
fn grant_add_after_the_largest_serial_does_not_overflow() {
    let list = format!(
        "{GRANT_LIST_HEADER}\ngrant W1AW 2001:db8:0:10::/60 {}\n",
        u64::MAX
    );
    let mut g = parse_grant_list(list.as_bytes()).unwrap();
    let block = Prefix::parse("2001:db8::/56").unwrap();
    let member = Prefix::parse("2001:db8:0:20::/60").unwrap();
    assert!(grant_add(&mut g, &block, "K1ABC", &member).is_err());
    assert_eq!(g.len(), 1);
}
