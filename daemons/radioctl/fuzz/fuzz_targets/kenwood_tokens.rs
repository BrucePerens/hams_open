// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Kenwood/Yaesu `;`-terminated tokenizer and the Kenwood, Yaesu and Elecraft engines fed
//! arbitrary bytes in arbitrary chunks. Properties: no panic; no buffer beyond the tokenizer's cap;
//! after any garbage a `;` and then a well-formed command is read back (resync).
//! Byte 0 picks the chunk size, byte 1 the engine, the rest is the stream.
#![no_main]

use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use radioctl_core::description::RigDescription;
use radioctl_core::engine::ProtocolEngine;
use radioctl_core::op::Op;
use radioctl_core::rigfile;
use radioctl_protocols::elecraft::ElecraftEngine;
use radioctl_protocols::kenwood::{KenwoodEngine, Token, Tokenizer};
use radioctl_protocols::yaesu::YaesuEngine;

const NOW: Duration = Duration::from_secs(5);
const DEBUG_SLACK: usize = 5 * (256 + 260) + 200;

fuzz_target!(|data: &[u8]| {
    let [chunk, select, stream @ ..] = data else {
        return;
    };
    let chunk = usize::from(*chunk).max(1);

    let mut tokenizer = Tokenizer::default();
    let base = format!("{tokenizer:?}").len();
    for piece in stream.chunks(chunk) {
        let _ = tokenizer.feed(piece, NOW);
        assert!(
            format!("{tokenizer:?}").len() <= base + DEBUG_SLACK,
            "tokenizer buffer grew"
        );
    }
    // Endless bytes with no terminator.
    for _ in 0..64 {
        let _ = tokenizer.feed(&[b'A'; 200], NOW);
    }
    assert!(
        format!("{tokenizer:?}").len() <= base + DEBUG_SLACK,
        "unterminated run grew"
    );
    let tokens = tokenizer.feed(b";FA00014074000;", NOW);
    assert!(
        tokens.contains(&Token::Command("FA00014074000".into())),
        "no resync after garbage: {tokens:?}"
    );

    match select % 3 {
        0 => {
            if let Ok(e) = KenwoodEngine::new(RigDescription::ts2000()) {
                drive(e, stream, chunk);
            }
        }
        1 => {
            let rig = rigfile::parse(include_str!("../../rigs/yaesu-ft-991a.toml")).expect("rig");
            if let Ok(e) = YaesuEngine::new(rig.description) {
                drive(e, stream, chunk);
            }
        }
        _ => {
            let rig = rigfile::parse(include_str!("../../rigs/elecraft-kx3.toml")).expect("rig");
            if let Ok(e) = ElecraftEngine::new(rig.description) {
                drive(e, stream, chunk);
            }
        }
    }
});

/// A read request, then the stream as the reply; the engine's buffer must stay bounded.
fn drive<E: ProtocolEngine + std::fmt::Debug>(mut engine: E, stream: &[u8], chunk: usize) {
    let _ = engine.encode(&Op::GetMode);
    let base = format!("{engine:?}").len();
    for piece in stream.chunks(chunk) {
        let _ = engine.feed(piece, NOW);
        assert!(
            format!("{engine:?}").len() <= base + DEBUG_SLACK + 4096,
            "engine buffer grew"
        );
    }
}
