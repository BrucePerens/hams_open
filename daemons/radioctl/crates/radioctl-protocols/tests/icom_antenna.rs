// SPDX-License-Identifier: AGPL-3.0-or-later
//! Antenna select on the IC-7610, IC-7760, IC-7850/7851, IC-7600 and IC-7800 (ANT1..N): CI-V command 12, sub-command
//! `00..03` for ANT1..4, data `00` = RX ANT off (IC-7610_ENG_CI-V_4.pdf and IC-7760_ENG_CI-V_2.pdf,
//! command table, command 12). The read form `12` answering `12 aa [rr]` is Hamlib 4.6.2's. No
//! radio is involved.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use radioctl_core::engine::Inbound;
use radioctl_core::op::{Observation, Op};
use radioctl_core::rigfile;
use radioctl_core::units::Level;
use radioctl_protocols::conformance::engine_for;
use radioctl_protocols::virtual_rig::VirtualRig;

fn shipped(id: &str) -> radioctl_core::description::RigDescription {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../rigs")
        .join(format!("{id}.toml"));
    rigfile::parse(&std::fs::read_to_string(path).expect("read"))
        .expect("loads")
        .description
}

// Tests [@ANCHOR: radioctl_civ_engine_encode_levels_and_filter]
// Tests [@ANCHOR: radioctl_virtual_civ_antenna]
#[test]
fn the_ic_7610_and_ic_7760_select_and_read_their_antennas_with_command_12() {
    for (id, ports) in [
        ("icom-ic-7610", 2u16),
        ("icom-ic-7760", 4),
        ("icom-ic-7851", 4),
        ("icom-ic-7600", 2),
        ("icom-ic-7800", 4),
    ] {
        let desc = shipped(id);
        assert_eq!(u16::from(desc.levels.antenna_ports), ports, "{id}");
        let mut engine = engine_for(&desc).expect("engine");
        let mut rig = VirtualRig::from_description(&desc).expect("rig");
        let now = Duration::from_secs(1);
        let set = engine
            .encode(&Op::SetLevel(Level::Antenna, ports))
            .expect("set");
        let sub = u8::try_from(ports - 1).expect("sub");
        assert_eq!(
            &set.bytes[4..set.bytes.len() - 1],
            &[0x12, sub, 0x00],
            "{id}"
        );
        engine.feed(&rig.feed(&set.bytes, now), now);
        let get = engine.encode(&Op::GetLevel(Level::Antenna)).expect("get");
        assert_eq!(&get.bytes[4..get.bytes.len() - 1], &[0x12], "{id}");
        let seen = engine.feed(&rig.feed(&get.bytes, now), now);
        assert!(
            seen.contains(&Inbound::Observation(Observation::Level(
                Level::Antenna,
                ports
            ))),
            "{id}: {seen:?}"
        );
        assert!(engine
            .encode(&Op::SetLevel(Level::Antenna, ports + 1))
            .is_err());
        assert!(engine.encode(&Op::SetLevel(Level::Antenna, 0)).is_err());
    }
}
