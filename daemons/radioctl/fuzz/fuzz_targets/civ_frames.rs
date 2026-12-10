// SPDX-License-Identifier: AGPL-3.0-or-later
//! The CI-V frame parser and the CI-V engine (power command replies, `FE` runs) fed arbitrary
//! bytes in arbitrary chunks. Properties: no panic; the parser's buffer stays bounded however long
//! the garbage or the run of `FE`; after any garbage a well-formed frame is still found (resync).
//! Byte 0 picks the chunk size, byte 1 the engine request, the rest is the stream.
#![no_main]

use std::sync::OnceLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use radioctl_core::engine::ProtocolEngine;
use radioctl_core::op::Op;
use radioctl_core::rigfile;
use radioctl_protocols::civ::{CivEngine, Frame, FrameParser, Parsed};

const NOW: Duration = Duration::from_secs(5);
/// Parser buffer cap (256) plus the largest chunk, in debug-print characters (at most 5 a byte).
const DEBUG_SLACK: usize = 5 * (256 + 260) + 200;

static DESC: OnceLock<radioctl_core::description::RigDescription> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let [chunk, request, stream @ ..] = data else {
        return;
    };
    let chunk = usize::from(*chunk).max(1);
    let desc = DESC.get_or_init(|| {
        rigfile::parse(include_str!("../../rigs/icom-ic-7300.toml"))
            .expect("shipped rig file")
            .description
    });

    // Parser alone: bounded buffer, then resync on a good frame.
    let mut parser = FrameParser::default();
    let base = format!("{parser:?}").len();
    for piece in stream.chunks(chunk) {
        let _ = parser.feed(piece, NOW);
        assert!(
            format!("{parser:?}").len() <= base + DEBUG_SLACK,
            "parser buffer grew"
        );
    }
    // An endless run of FE must not grow it either.
    for _ in 0..64 {
        let _ = parser.feed(&[0xFE; 200], NOW);
    }
    assert!(
        format!("{parser:?}").len() <= base + DEBUG_SLACK,
        "FE run grew the buffer"
    );
    let good = Frame {
        to: 0xE0,
        from: 0x94,
        cmd: 0x18,
        data: vec![0x01],
    };
    let found = parser.feed(&good.to_bytes(), NOW);
    assert!(
        found.contains(&Parsed::Frame(good.clone())),
        "no resync after garbage: {found:?}"
    );

    // The engine: a request, then the stream as the reply.
    let Ok(mut engine) = CivEngine::new(desc.clone()) else {
        return;
    };
    let op = match request % 5 {
        0 => Op::SetPowerState(false),
        1 => Op::SetPowerState(true),
        2 => Op::GetPower,
        3 => Op::GetMode,
        _ => Op::GetPtt,
    };
    let _ = engine.encode(&op);
    let base = format!("{engine:?}").len();
    for piece in stream.chunks(chunk) {
        let _ = engine.feed(piece, NOW);
        assert!(
            format!("{engine:?}").len() <= base + DEBUG_SLACK + 4096,
            "engine buffer grew"
        );
    }
    // A radio's ack of the power command (address, controller, 18 00, FB) in the middle of junk.
    let ack = Frame {
        to: 0xE0,
        from: 0x94,
        cmd: 0xFB,
        data: vec![],
    }
    .to_bytes();
    let _ = engine.feed(&ack, NOW);
});
