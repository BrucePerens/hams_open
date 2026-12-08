// SPDX-License-Identifier: AGPL-3.0-or-later
//! A DNS answer from a resolver: `parse_tlsa` never panics and every record it returns lies inside the packet; `tlsa_query` on any
//! host name either refuses or builds a packet of at most 512 bytes.
#![no_main]
use hams_net_core::dane::{parse_tlsa, tlsa_query};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for (_, _, _, d) in parse_tlsa(data) {
        assert!(d.len() <= data.len());
    }
    if let Ok(host) = std::str::from_utf8(data) {
        if let Ok(q) = tlsa_query(host, 443, 7) {
            assert!(q.len() <= 512);
        }
    }
});
