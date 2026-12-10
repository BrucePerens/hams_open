// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a browser (or anything on the port) can send the status page: the request line, then the path it names.
//! Nothing panics; an accepted line names a path starting with `/`.
#![no_main]
use libfuzzer_sys::fuzz_target;
use seplos_rs::history::History;
use seplos_rs::web::{parse_request_line, respond};

fuzz_target!(|data: &[u8]| {
    if let Ok((_head, path)) = parse_request_line(data) {
        assert!(path.starts_with('/'));
        let h = History::new(0);
        let _ = respond(&path, &h);
    }
    if let Ok(path) = std::str::from_utf8(data) {
        let _ = respond(path, &History::new(0));
    }
});
