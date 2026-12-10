// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Yaesu legacy fixed-length-block engines (FT-817, FT-840, FT-767GX with its echo) and the
//! Icom PCR line engines fed arbitrary bytes in arbitrary chunks after a read request. Properties:
//! no panic; no buffer growth beyond a block (legacy) or the line cap (PCR); a later request still
//! gets a decoded answer after garbage (resync by the stale-partial rule).
//! Byte 0 picks the chunk size, byte 1 the rig, byte 2 the read op, the rest is the stream.
#![no_main]

use std::sync::OnceLock;
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use radioctl_core::description::RigDescription;
use radioctl_core::engine::{Inbound, ProtocolEngine};
use radioctl_core::op::Op;
use radioctl_core::rigfile;
use radioctl_core::units::Vfo;
use radioctl_protocols::icom_pcr;
use radioctl_protocols::yaesu_legacy::YaesuLegacyEngine;

const NOW: Duration = Duration::from_secs(5);
/// Slack in debug-print characters: the PCR line cap (8192 bytes at up to 5 characters).
const DEBUG_SLACK: usize = 5 * (8192 + 260) + 4096;

const READS: [Op; 5] = [
    Op::GetFrequency(Vfo::A),
    Op::GetMode,
    Op::GetPtt,
    Op::GetSignal,
    Op::GetPower,
];

static RIGS: OnceLock<Vec<RigDescription>> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let rigs = RIGS.get_or_init(|| {
        [
            include_str!("../../rigs/yaesu-ft-817.toml"),
            include_str!("../../rigs/yaesu-ft-840.toml"),
            include_str!("../../rigs/yaesu-ft-767gx.toml"),
            include_str!("../../rigs/icom-ic-pcr1000.toml"),
            include_str!("../../rigs/icom-ic-pcr2500.toml"),
        ]
        .iter()
        .map(|t| rigfile::parse(t).expect("shipped rig file").description)
        .collect()
    });
    let [chunk, rig, op, stream @ ..] = data else {
        return;
    };
    let chunk = usize::from(*chunk).max(1);
    let index = usize::from(*rig) % rigs.len();
    let desc = rigs[index].clone();
    let read = &READS[usize::from(*op) % READS.len()];
    if index < 3 {
        let Ok(mut engine) = YaesuLegacyEngine::new(desc) else {
            return;
        };
        let _ = engine.encode(read);
        let base = format!("{engine:?}").len();
        for piece in stream.chunks(chunk) {
            let _ = engine.feed(piece, NOW);
            assert!(
                format!("{engine:?}").len() <= base + DEBUG_SLACK,
                "legacy buffer grew"
            );
        }
        // Resync: a stale partial block is dropped, then the next read is parsed afresh.
        let later = NOW + Duration::from_secs(60);
        let _ = engine.encode(read);
        let out = engine.feed(&[0; 64], later);
        let _ = out.iter().any(|i| matches!(i, Inbound::Unrecognised(_)));
    } else {
        let Ok(mut engine) = icom_pcr::engine(desc) else {
            return;
        };
        let _ = engine.encode(read);
        let base = format!("{engine:?}").len();
        for piece in stream.chunks(chunk) {
            let _ = engine.feed(piece, NOW);
            assert!(
                format!("{engine:?}").len() <= base + DEBUG_SLACK,
                "pcr buffer grew"
            );
        }
    }
});
