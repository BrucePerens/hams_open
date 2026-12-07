#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The list of destinations the directory did not know stays bounded under a flood of distinct addresses.
use hams_net_core::directory::{Prefix60, Record};
use hams_net_core::peers::{LinkType, PeerTable, Wg};
use std::cell::Cell;
use std::net::Ipv6Addr;
use std::rc::Rc;

struct NoWg;
impl Wg for NoWg {
    fn add_peer(&mut self, _: &str, _: &str, _: &str, _: Prefix60) -> Result<(), String> {
        Ok(())
    }
    fn remove_peer(&mut self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
}

// Tests [@ANCHOR: hams_net_core_peers_on_packet]
#[test]
fn a_flood_of_unknown_destinations_does_not_remember_them_all() {
    let asked = Rc::new(Cell::new(0u32));
    let a = Rc::clone(&asked);
    let lookup = move |_: Ipv6Addr| -> Option<Record> {
        a.set(a.get() + 1);
        None
    };
    let mut t = PeerTable::new(lookup, NoWg, "wg0", LinkType::Internet).unwrap();
    let first = Ipv6Addr::from(1u128 << 70);
    assert_eq!(t.on_packet(first, 1000.0), Ok(None));
    assert_eq!(asked.get(), 1);
    assert_eq!(t.on_packet(first, 1001.0), Ok(None));
    assert_eq!(asked.get(), 1, "a refusal inside the window is remembered");
    for i in 2..20_000u128 {
        let _ = t.on_packet(Ipv6Addr::from(i << 70), 1002.0);
    }
    let before = asked.get();
    let _ = t.on_packet(first, 1003.0);
    assert_eq!(
        asked.get(),
        before + 1,
        "the oldest refusals are forgotten once the list is full"
    );
}
