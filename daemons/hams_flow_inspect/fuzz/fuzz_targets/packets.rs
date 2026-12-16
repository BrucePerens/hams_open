// SPDX-License-Identifier: AGPL-3.0-or-later
//! Arbitrary queued IP packets, several per run so flows build up: nothing panics and the flow table stays bounded.
//! Each packet is a two-byte length and that many bytes; the hello readers also see the whole input.
#![no_main]
use hams_flow_inspect::flow::{Inspector, MAX_FLOWS};
use hams_flow_inspect::hello;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

fuzz_target!(|data: &[u8]| {
    let _ = hello::client_hello(data);
    let _ = hello::server_hello(data);
    let _ = hello::ssh_kexinit(data);
    let _ = hello::plain_start(data);
    let _ = hello::dns(data);
    let (mut ins, now, mut rest) = (Inspector::new(), Instant::now(), data);
    while let [a, b, tail @ ..] = rest {
        let n = usize::from(u16::from_be_bytes([*a, *b])).min(tail.len());
        let _ = ins.packet(&tail[..n], now);
        let _ = Inspector::describe(&tail[..n]);
        rest = &tail[n..];
    }
    assert!(ins.flows() <= MAX_FLOWS);
    ins.sweep(now);
});
