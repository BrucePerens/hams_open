// SPDX-License-Identifier: AGPL-3.0-or-later
//! Directory answers from hams.com: `parse_lookup`, `parse_hubs` and `Prefix60::parse` never panic, and a parsed /60 prints as the
//! text it was parsed from (normalised) and parses again to itself.
#![no_main]
use hams_net_core::directory::{parse_hubs, parse_lookup, Prefix60};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = parse_lookup(text);
    let _ = parse_hubs(text);
    if let Ok(p) = Prefix60::parse(text) {
        assert_eq!(Prefix60::parse(&p.to_string()), Ok(p));
    }
});
