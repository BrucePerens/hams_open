// SPDX-License-Identifier: AGPL-3.0-or-later
//! Semantic property tests for the CAT reply parsers (Kenwood, Elecraft, Yaesu newcat and legacy,
//! Icom CI-V). `robustness.rs` and `parser_props.rs` prove no byte sequence panics; these prove
//! what the parsers say about the radio is safe:
//!
//! * a garbled or truncated reply to a PTT read never reads as "unkeyed" (`Ptt(false)`) unless
//!   the damage left a well-formed unkeyed reply;
//! * a frequency read of VFO A never comes back labelled VFO B, and the reverse;
//! * a frequency or mode the rig reports reads back, through the engine, exactly as the encoder
//!   wrote it.
//!
//! Everything runs on `VirtualRig` and the engines' pure parsers; no transmitter is keyed.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use proptest::prelude::*;
use radioctl_core::description::RigDescription;
use radioctl_core::engine::{Inbound, ProtocolEngine};
use radioctl_core::op::{Observation, Op};
use radioctl_core::rigfile;
use radioctl_core::units::{Hz, Vfo};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::elecraft::ElecraftEngine;
use radioctl_protocols::kenwood::KenwoodEngine;
use radioctl_protocols::virtual_rig::{PanelChange, VirtualRig};
use radioctl_protocols::yaesu::YaesuEngine;
use radioctl_protocols::yaesu_legacy::YaesuLegacyEngine;

const NOW: Duration = Duration::from_secs(5);

fn shipped(text: &str) -> RigDescription {
    rigfile::parse(text).expect("shipped rig file").description
}

type Make = fn() -> (RigDescription, Box<dyn ProtocolEngine>);

fn kenwood() -> (RigDescription, Box<dyn ProtocolEngine>) {
    let d = shipped(include_str!("../../../../rigs/kenwood-ts-590sg.toml"));
    (d.clone(), Box::new(KenwoodEngine::new(d).expect("engine")))
}
fn elecraft() -> (RigDescription, Box<dyn ProtocolEngine>) {
    let d = shipped(include_str!("../../../../rigs/elecraft-kx3.toml"));
    (d.clone(), Box::new(ElecraftEngine::new(d).expect("engine")))
}
fn yaesu() -> (RigDescription, Box<dyn ProtocolEngine>) {
    let d = shipped(include_str!("../../../../rigs/yaesu-ft-991a.toml"));
    (d.clone(), Box::new(YaesuEngine::new(d).expect("engine")))
}
fn yaesu_legacy() -> (RigDescription, Box<dyn ProtocolEngine>) {
    let d = shipped(include_str!("../../../../rigs/yaesu-ft-817.toml"));
    (
        d.clone(),
        Box::new(YaesuLegacyEngine::new(d).expect("engine")),
    )
}
fn civ() -> (RigDescription, Box<dyn ProtocolEngine>) {
    let d = shipped(include_str!("../../../../rigs/icom-ic-7300.toml"));
    (d.clone(), Box::new(CivEngine::new(d).expect("engine")))
}

const RIGS: [(&str, Make); 5] = [
    ("kenwood", kenwood),
    ("elecraft", elecraft),
    ("yaesu", yaesu),
    ("yaesu_legacy", yaesu_legacy),
    ("civ", civ),
];

/// The bytes a virtual rig answers `op` with, in the state `setup` left it.
fn reply_to(make: Make, setup: &[PanelChange], op: &Op) -> Vec<u8> {
    let (desc, mut engine) = make();
    let mut rig = VirtualRig::from_description(&desc).expect("rig");
    for change in setup {
        let _ = rig.front_panel(*change);
    }
    let request = engine.encode(op).expect("encode");
    rig.feed(&request.bytes, NOW)
}

fn observations(make: Make, request_op: &Op, bytes: &[u8]) -> Vec<Observation> {
    let (_, mut engine) = make();
    engine.encode(request_op).expect("encode");
    engine
        .feed(bytes, NOW)
        .into_iter()
        .filter_map(|i| match i {
            Inbound::Observation(o) => Some(o),
            _ => None,
        })
        .collect()
}

/// The unkeyed replies each rig gives to a PTT read.
fn unkeyed_reply(make: Make) -> Vec<u8> {
    reply_to(make, &[PanelChange::Ptt(false)], &Op::GetPtt)
}

fn keyed_reply(make: Make) -> Vec<u8> {
    reply_to(make, &[PanelChange::Ptt(true)], &Op::GetPtt)
}

/// The rigs whose PTT reply is a framed, self-checking message. The legacy Yaesu reply to a
/// TX-status read is one unframed byte whose top bit is the whole answer (the FT-817 manual's
/// definition), so one damaged byte is indistinguishable from a valid reply and is excluded.
const FRAMED: [(&str, Make); 4] = [
    ("kenwood", kenwood),
    ("elecraft", elecraft),
    ("yaesu", yaesu),
    ("civ", civ),
];

#[test]
fn canonical_ptt_replies_read_correctly() {
    for (name, make) in RIGS {
        let keyed = keyed_reply(make);
        let unkeyed = unkeyed_reply(make);
        assert!(!keyed.is_empty(), "{name}: no keyed reply");
        assert!(
            observations(make, &Op::GetPtt, &keyed).contains(&Observation::Ptt(true)),
            "{name}: keyed reply {keyed:?}"
        );
        assert!(
            observations(make, &Op::GetPtt, &unkeyed).contains(&Observation::Ptt(false)),
            "{name}: unkeyed reply {unkeyed:?}"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Safety: damage to a keyed reply that is not a well-formed unkeyed reply never reads as
    /// unkeyed. Truncation at any point, one byte replaced, or junk spliced in.
    #[test]
    fn damaged_keyed_reply_never_reads_unkeyed(
        rig in 0usize..FRAMED.len(),
        cut in 0usize..64,
        pos in 0usize..64,
        byte in any::<u8>(),
        junk in proptest::collection::vec(any::<u8>(), 0..8),
        mode in 0u8..3,
    ) {
        let (name, make) = FRAMED[rig];
        let keyed = keyed_reply(make);
        let unkeyed = unkeyed_reply(make);
        let mut damaged = keyed.clone();
        match mode {
            0 => damaged.truncate(cut.min(damaged.len())),
            1 => { let at = pos % damaged.len(); damaged[at] = byte; }
            _ => { let at = pos.min(damaged.len()); damaged.splice(at..at, junk.iter().copied()); }
        }
        let seen = observations(make, &Op::GetPtt, &damaged);
        if seen.contains(&Observation::Ptt(false)) {
            // Only a damaged reply that is now a well-formed unkeyed reply may say so: it must
            // contain the whole canonical unkeyed reply.
            let contains_unkeyed = damaged.windows(unkeyed.len()).any(|w| w == unkeyed.as_slice());
            prop_assert!(
                contains_unkeyed,
                "{name}: {damaged:?} (from {keyed:?}) read as unkeyed"
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Safety: whatever arrives after a PTT read, unkeyed is only reported for a well-formed
    /// unkeyed reply; noise is never read as "not transmitting".
    #[test]
    fn noise_after_a_ptt_read_never_reads_unkeyed(
        rig in 0usize..FRAMED.len(),
        noise in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let (name, make) = FRAMED[rig];
        let unkeyed = unkeyed_reply(make);
        if observations(make, &Op::GetPtt, &noise).contains(&Observation::Ptt(false)) {
            prop_assert!(
                noise.windows(unkeyed.len()).any(|w| w == unkeyed.as_slice()),
                "{name}: noise {noise:?} read as unkeyed"
            );
        }
    }

    /// A frequency set on VFO A or B reads back from that VFO, labelled with that VFO, whatever
    /// the other VFO holds: split and VFO B frequencies never swap.
    #[test]
    fn vfo_frequencies_round_trip_and_never_swap(
        rig in 0usize..RIGS.len(),
        a in 1_000_000u64..29_000_000,
        b in 1_000_000u64..29_000_000,
    ) {
        let (name, make) = RIGS[rig];
        let (a, b) = (Hz(a / 10 * 10), Hz(b / 10 * 10));
        prop_assume!(a != b);
        let (desc, mut engine) = make();
        let mut rig_state = VirtualRig::from_description(&desc).expect("rig");
        let mut seen = Vec::new();
        for op in [
            Op::SetFrequency(Vfo::A, a),
            Op::SetFrequency(Vfo::B, b),
            Op::GetFrequency(Vfo::B),
            Op::GetFrequency(Vfo::A),
        ] {
            let Ok(request) = engine.encode(&op) else { continue };
            let reply = rig_state.feed(&request.bytes, NOW);
            for inbound in engine.feed(&reply, NOW) {
                if let Inbound::Observation(Observation::Frequency(vfo, hz)) = inbound {
                    if matches!(op, Op::GetFrequency(_)) { seen.push((vfo, hz)); }
                }
            }
        }
        prop_assert!(!seen.is_empty(), "{name}: no frequency was read back");
        for (vfo, hz) in seen {
            let want = if vfo == Vfo::A { a } else { b };
            prop_assert_eq!(hz, want, "{}: {:?} read {:?}", name, vfo, hz);
        }
    }

    /// A mode set through the encoder reads back as the same mode.
    #[test]
    fn mode_round_trips(rig in 0usize..RIGS.len(), pick in 0usize..16) {
        let (name, make) = RIGS[rig];
        let (desc, mut engine) = make();
        let modes: Vec<_> = desc.mode_codes.iter().map(|(m, _)| *m).collect();
        prop_assume!(!modes.is_empty());
        let mode = modes[pick % modes.len()];
        let mut rig_state = VirtualRig::from_description(&desc).expect("rig");
        let Ok(set) = engine.encode(&Op::SetMode(mode)) else { return Ok(()); };
        let _ = engine.feed(&rig_state.feed(&set.bytes, NOW), NOW);
        let get = engine.encode(&Op::GetMode).expect("encode");
        let seen: Vec<_> = engine
            .feed(&rig_state.feed(&get.bytes, NOW), NOW)
            .into_iter()
            .filter_map(|i| match i { Inbound::Observation(Observation::Mode(m)) => Some(m), _ => None })
            .collect();
        prop_assert!(seen.contains(&mode), "{}: set {:?}, read {:?}", name, mode, seen);
    }

    /// The Elecraft RIT/XIT offset text parses back to the offset it encodes, and the
    /// power-amplifier and offset parsers take any text without panicking.
    #[test]
    fn elecraft_offset_round_trips(hz in -9999i16..=9999, text in ".{0,40}") {
        let encoded = radioctl_protocols::elecraft::signed_offset(hz);
        prop_assert_eq!(radioctl_protocols::elecraft::parse_offset(&encoded), Some(hz));
        let _ = radioctl_protocols::elecraft::parse_offset(&text);
        let _ = radioctl_protocols::elecraft::parse_power_amplifier(&text);
    }
}
