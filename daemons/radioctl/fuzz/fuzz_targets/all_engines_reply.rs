// SPDX-License-Identifier: AGPL-3.0-or-later
//! Every shipped rig's protocol engine (all families, through `conformance::engine_for`) fed
//! arbitrary reply bytes after the engine has encoded a read request, as the driver does. Bytes
//! 0-1 pick the rig, byte 2 the read op, byte 3 the split point of the reply. No input may panic.
//! Complements `engine_feed`, which covers only eight hand-picked engines.
#![no_main]

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use radioctl_core::description::RigDescription;
use radioctl_core::op::Op;
use radioctl_core::rigfile;
use radioctl_core::units::Vfo;
use radioctl_protocols::conformance::engine_for;

const NOW: Duration = Duration::from_secs(5);

const READS: [Op; 7] = [
    Op::GetFrequency(Vfo::A),
    Op::GetFrequency(Vfo::B),
    Op::GetMode,
    Op::GetPtt,
    Op::GetSignal,
    Op::GetModelId,
    Op::GetFirmware,
];

static RIGS: OnceLock<Vec<RigDescription>> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let rigs = RIGS.get_or_init(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rigs");
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("rigs dir") {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|e| e == "toml") {
                let text = std::fs::read_to_string(&path).expect("read");
                out.push(rigfile::parse(&text).expect("shipped rig file").description);
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    });
    let [r0, r1, op, split, rest @ ..] = data else {
        return;
    };
    let index = (usize::from(*r0) << 8 | usize::from(*r1)) % rigs.len();
    let Ok(mut engine) = engine_for(&rigs[index]) else {
        return;
    };
    let _ = engine.encode(&READS[usize::from(*op) % READS.len()]);
    let cut = usize::from(*split).min(rest.len());
    let (first, second) = rest.split_at(cut);
    let _ = engine.feed(first, NOW);
    let _ = engine.feed(second, NOW);
    // A second request after a (possibly garbled) reply, as the poll loop does.
    let _ = engine.encode(&READS[usize::from(*op / 7) % READS.len()]);
    let _ = engine.feed(rest, NOW);
});
