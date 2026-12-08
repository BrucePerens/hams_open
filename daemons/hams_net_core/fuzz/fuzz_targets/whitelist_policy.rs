// SPDX-License-Identifier: AGPL-3.0-or-later
//! Whitelist text and the host and path of a request: no panic. The first line of the input is a host, the second a path, the rest the
//! whitelist file.
#![no_main]
use hams_net_core::policy::Whitelist;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut lines = text.splitn(3, '\n');
    let (host, path, rest) = (
        lines.next().unwrap_or(""),
        lines.next().unwrap_or(""),
        lines.next().unwrap_or(""),
    );
    let mut w = Whitelist::parse(rest);
    let _ = w.permits(host);
    let _ = w.permits_path(host, path);
    w.add_site(host, vec![path.to_string()]);
    let _ = w.permits_path(host, path);
});
