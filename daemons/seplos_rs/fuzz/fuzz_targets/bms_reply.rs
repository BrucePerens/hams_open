// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a serial line can hand the monitor: a reply frame, and the INFO field of a frame whose checksums are right (so the telemetry
//! decoder is reached). Nothing panics; a frame `decode_reply` accepts carries only hex digits.
#![no_main]
use libfuzzer_sys::fuzz_target;
use seplos_rs::protocol::{decode_reply, encode_request};
use seplos_rs::telemetry;

fuzz_target!(|data: &[u8]| {
    if let Ok(info) = decode_reply(data) {
        assert!(info.iter().all(u8::is_ascii_hexdigit));
        let _ = telemetry::parse(&info);
    }
    // A request frame has the reply layout (the response byte is the command, so use 0): checksums valid, INFO arbitrary.
    let frame = encode_request(0, 0, data);
    if let Ok(info) = decode_reply(&frame) {
        let _ = telemetry::parse(&info);
    }
    let _ = telemetry::parse(data);
});
