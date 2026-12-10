// SPDX-License-Identifier: AGPL-3.0-or-later
//! CAT power on and off, CI-V, Kenwood and Yaesu: the engine against the virtual rig (which ignores everything while
//! off and wakes only on `18 01` behind enough `FE` bytes) and behind the real actor, so the
//! stage with the boot wait runs. Nothing leaves the machine; no radio is powered.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use radioctl_core::description::{CivPowerOnPort, CivWakeTable, RigDescription};
use radioctl_core::engine::{Inbound, ProtocolEngine, ReplyKind};
use radioctl_core::op::{Observation, Op};
use radioctl_core::rig::{spawn_current, RigOptions};
use radioctl_core::rigfile;
use radioctl_core::serial::LinkStatus;
use radioctl_core::units::{Hz, Vfo};
use radioctl_protocols::civ::{CivEngine, POWER_ON_WAIT};
use radioctl_protocols::io::spawn_virtual_rig;
use radioctl_protocols::virtual_rig::VirtualRig;
use tokio::runtime::Handle;
use tokio::sync::watch;

const NOW: Duration = Duration::from_secs(10);

fn shipped(id: &str) -> RigDescription {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../rigs")
        .join(format!("{id}.toml"));
    rigfile::parse(&std::fs::read_to_string(path).expect("read"))
        .expect("loads")
        .description
}

fn leading_fe(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|b| **b == 0xFE).count()
}

// Tests [@ANCHOR: radioctl_core_civ_wake_table_fe_count]
// Tests [@ANCHOR: radioctl_core_description_civ_wake_table]
#[test]
fn the_wake_counts_are_the_guides_tables() {
    let std = CivWakeTable::Standard;
    let rows = [
        (4800, 7),
        (9600, 13),
        (19_200, 25),
        (38_400, 50),
        (57_600, 75),
        (115_200, 150),
    ];
    for (baud, n) in rows {
        assert_eq!(std.fe_count(baud), n, "standard at {baud}");
    }
    let compact = CivWakeTable::Compact;
    for (baud, n) in [
        (4800, 5),
        (9600, 9),
        (19_200, 20),
        (38_400, 40),
        (57_600, 59),
        (115_200, 119),
    ] {
        assert_eq!(compact.fe_count(baud), n, "compact at {baud}");
    }
    // Between rows and below the first: the next higher row. Above the last: scaled up. Unknown:
    // the last row.
    assert_eq!(std.fe_count(1200), 7);
    assert_eq!(std.fe_count(14_400), 25);
    assert_eq!(std.fe_count(230_400), 300);
    assert_eq!(std.fe_count(0), 150);
}

// Tests [@ANCHOR: radioctl_civ_engine_power_on_frame]
// Tests [@ANCHOR: radioctl_civ_engine_set_line_baud]
// Tests [@ANCHOR: radioctl_civ_engine_encode_stages]
#[test]
fn power_on_is_the_wake_run_then_18_01_and_off_is_18_00() {
    let desc = shipped("icom-ic-7610");
    let addr = desc.civ.as_ref().expect("civ").address;
    let mut engine = CivEngine::new(desc).expect("engine");
    engine.set_line_baud(19_200);
    let stages = engine
        .encode_stages(&Op::SetPowerState(true))
        .expect("encode")
        .expect("a power-on is a timed stage");
    assert_eq!(stages.len(), 1);
    assert_eq!(stages[0].wait, POWER_ON_WAIT);
    let bytes = &stages[0].bytes;
    assert_eq!(leading_fe(bytes), 25, "25 FE at 19200 bps (IC-7610 guide)");
    assert_eq!(bytes[25..], [addr, 0xE0, 0x18, 0x01, 0xFD]);
    assert_eq!(
        engine.encode(&Op::SetPowerState(true)).expect("on").bytes,
        *bytes
    );

    assert!(engine
        .encode_stages(&Op::SetPowerState(false))
        .expect("off")
        .is_none());
    let off = engine.encode(&Op::SetPowerState(false)).expect("off");
    assert_eq!(off.bytes, [0xFE, 0xFE, addr, 0xE0, 0x18, 0x00, 0xFD]);
    assert_eq!(off.reply, ReplyKind::Ack);

    // The IC-9700 guide has its own, shorter table.
    let desc = shipped("icom-ic-9700");
    assert_eq!(
        desc.civ.as_ref().expect("civ").wake_table,
        CivWakeTable::Compact
    );
    let mut nine = CivEngine::new(desc).expect("engine");
    nine.set_line_baud(115_200);
    assert_eq!(leading_fe(&nine.power_on_frame()), 119);
}

// Tests [@ANCHOR: radioctl_core_rigfile_civ_wake_table_name]
// Tests [@ANCHOR: radioctl_core_rigfile_civ_power_on_port_name]
// Tests [@ANCHOR: radioctl_core_description_civ_power_on_port]
#[test]
fn the_rig_files_say_which_radios_can_and_where() {
    use radioctl_core::capability::Capability;
    for id in [
        "icom-ic-705",
        "icom-ic-7300",
        "icom-ic-7600",
        "icom-ic-7610",
        "icom-ic-7760",
        "icom-ic-7800",
        "icom-ic-7851",
        "icom-ic-9700",
    ] {
        assert!(
            shipped(id).capabilities.has(Capability::PowerControl),
            "{id}"
        );
    }
    // The IC-7100 and older radios have no claim.
    assert!(!shipped("icom-ic-7100")
        .capabilities
        .has(Capability::PowerControl));
    let port = |id: &str| shipped(id).civ.expect("civ").power_on_port;
    assert_eq!(port("icom-ic-7600"), CivPowerOnPort::RemoteJack);
    assert_eq!(port("icom-ic-7760"), CivPowerOnPort::UsbPort);
    assert_eq!(port("icom-ic-7610"), CivPowerOnPort::Unstated);
}

#[test]
fn a_radio_without_the_capability_refuses_both() {
    let mut engine = CivEngine::new(shipped("icom-ic-7100")).expect("engine");
    for on in [true, false] {
        assert!(engine.encode(&Op::SetPowerState(on)).is_err());
    }
    assert!(engine.encode_stages(&Op::SetPowerState(true)).is_err());
}

// Tests [@ANCHOR: radioctl_virtual_feed_while_off]
#[test]
fn a_virtual_rig_that_is_off_ignores_commands_and_wakes_on_enough_fe() {
    let desc = shipped("icom-ic-7610");
    let mut engine = CivEngine::new(desc.clone()).expect("engine");
    engine.set_line_baud(9600);
    let mut rig = VirtualRig::from_description(&desc).expect("rig");

    let off = engine.encode(&Op::SetPowerState(false)).expect("off");
    assert_eq!(
        engine.feed(&rig.feed(&off.bytes, NOW), NOW),
        vec![Inbound::Ack]
    );
    assert!(!rig.state().powered);

    // Off: a read gets no answer, and an ordinary 18 01 does not wake it.
    let read = engine.encode(&Op::GetFrequency(Vfo::A)).expect("read");
    assert!(rig.feed(&read.bytes, NOW).is_empty());
    let plain = engine
        .encode(&Op::SetPowerState(false))
        .expect("frame")
        .bytes
        .iter()
        .copied()
        .map(|b| if b == 0x00 { 0x01 } else { b })
        .collect::<Vec<u8>>();
    assert!(rig.feed(&plain, NOW).is_empty());
    assert!(!rig.state().powered);

    // The wake run for 9600 bps wakes it; it answers FB and then answers commands again, with the
    // state it had.
    let wake = engine.encode(&Op::SetPowerState(true)).expect("on");
    assert_eq!(leading_fe(&wake.bytes), 13);
    assert_eq!(
        engine.feed(&rig.feed(&wake.bytes, NOW), NOW),
        vec![Inbound::Ack]
    );
    assert!(rig.state().powered);
    let answer = rig.feed(&read.bytes, NOW);
    assert_eq!(
        engine.feed(&answer, NOW),
        vec![Inbound::Observation(Observation::Frequency(
            Vfo::A,
            Hz(14_074_000)
        ))]
    );
}

// Tests [@ANCHOR: radioctl_core_actor_run_stages]
#[tokio::test]
async fn behind_the_actor_power_off_goes_dark_and_power_on_wakes_after_the_wait() {
    let desc = shipped("icom-ic-9700");
    let mut engine = CivEngine::new(desc.clone()).expect("engine");
    engine.set_line_baud(19_200);
    let rig = VirtualRig::from_description(&desc).expect("virtual rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig, Duration::ZERO);
    let (_status, watcher) = watch::channel(LinkStatus::Connected {
        port: PathBuf::from("/dev/virtual"),
        generation: 1,
    });
    let mut options = RigOptions::default();
    options.poll.enabled = false;
    options.default_timeout = Duration::from_secs(5);
    options.link_watch = Some(watcher);
    let handle = spawn_current(engine, stream, options).expect("spawn");

    handle.execute(Op::SetPowerState(false)).await.expect("off");
    assert!(!control.state().powered);
    assert!(
        handle
            .execute_within(Op::GetFrequency(Vfo::A), Duration::from_millis(300))
            .await
            .is_err(),
        "a radio that is off answers nothing"
    );

    let started = std::time::Instant::now();
    handle.execute(Op::SetPowerState(true)).await.expect("on");
    assert!(started.elapsed() >= POWER_ON_WAIT, "the boot wait is kept");
    assert!(control.state().powered);
    handle
        .execute(Op::GetFrequency(Vfo::A))
        .await
        .expect("answers after the wake");
}

// ---- Kenwood and Yaesu ----

use radioctl_protocols::conformance::engine_for;

/// Writes every stage of a power-on to the rig, as the actor would, returning what it answered.
fn run_stages(engine: &mut dyn ProtocolEngine, rig: &mut VirtualRig, op: &Op) -> Vec<Inbound> {
    let stages = engine
        .encode_stages(op)
        .expect("encode")
        .expect("a power-on is a timed sequence");
    let mut seen = Vec::new();
    for stage in stages {
        let answer = rig.feed(&stage.bytes, NOW);
        seen.extend(engine.feed(&answer, NOW));
    }
    seen
}

// Tests [@ANCHOR: radioctl_ps_power_set]
// Tests [@ANCHOR: radioctl_ps_power_read]
// Tests [@ANCHOR: radioctl_ps_power_decode]
// Tests [@ANCHOR: radioctl_ps_power_on_stages]
// Tests [@ANCHOR: radioctl_kenwood_engine_encode_stages]
// Tests [@ANCHOR: radioctl_ts890_engine_encode_stages]
// Tests [@ANCHOR: radioctl_yaesu_engine_encode_stages]
// Tests [@ANCHOR: radioctl_ylegacy_engine_encode_stages]
// Tests [@ANCHOR: radioctl_virtual_ps_command]
#[test]
fn ascii_and_legacy_rigs_go_off_ignore_commands_and_wake_on_dummy_then_power_on() {
    for id in [
        "kenwood-ts-590sg",
        "kenwood-ts-480",
        "kenwood-ts-890s",
        "kenwood-ts-990s",
        "kenwood-ts-870s",
        "kenwood-ts-570d",
        "kenwood-ts-570s",
        "yaesu-ft-991a",
        "yaesu-ftdx-5000",
        "yaesu-ft-817",
    ] {
        let desc = shipped(id);
        let mut engine = engine_for(&desc).expect("engine");
        let mut rig = VirtualRig::from_description(&desc).expect("rig");
        let legacy = id == "yaesu-ft-817";

        // Off. A Kenwood or Yaesu set has no answer; the radio goes dark.
        let off = if legacy {
            run_stages(engine.as_mut(), &mut rig, &Op::SetPowerState(false));
            None
        } else {
            let request = engine.encode(&Op::SetPowerState(false)).expect("off");
            assert_eq!(request.bytes, b"PS0;", "{id}");
            assert!(rig.feed(&request.bytes, NOW).is_empty(), "{id}");
            Some(request)
        };
        let _ = off;
        assert!(!rig.state().powered, "{id}: off");

        // While off: PS1; alone (no dummy first) does not wake it, and reads get no answer.
        if legacy {
            assert!(rig.feed(&[0, 0, 0, 0, 0x0F], NOW).is_empty());
        } else {
            assert!(rig.feed(b"PS1;", NOW).is_empty(), "{id}");
        }
        assert!(!rig.state().powered, "{id}: no wake without the dummy");
        let read = engine.encode(&Op::GetFrequency(Vfo::A)).expect("read");
        assert!(
            rig.feed(&read.bytes, NOW).is_empty(),
            "{id}: silent while off"
        );

        // The wake sequence brings it back, with its state.
        let seen = run_stages(engine.as_mut(), &mut rig, &Op::SetPowerState(true));
        assert!(rig.state().powered, "{id}: woke");
        if !legacy {
            assert!(
                seen.contains(&Inbound::Observation(Observation::PowerState(true))),
                "{id}: PS1; reported: {seen:?}"
            );
            let ps = engine.encode(&Op::GetPowerState).expect("read PS");
            assert_eq!(ps.bytes, b"PS;");
            assert_eq!(
                engine.feed(&rig.feed(&ps.bytes, NOW), NOW),
                vec![Inbound::Observation(Observation::PowerState(true))],
                "{id}"
            );
        }
        let answer = rig.feed(&read.bytes, NOW);
        assert!(!answer.is_empty(), "{id}: answers after the wake");
    }
}

#[test]
fn the_wake_waits_follow_the_books() {
    let waits = |id: &str| {
        let desc = shipped(id);
        let mut engine = engine_for(&desc).expect("engine");
        engine
            .encode_stages(&Op::SetPowerState(true))
            .expect("ok")
            .expect("stages")
            .iter()
            .map(|s| (s.bytes.clone(), s.wait))
            .collect::<Vec<_>>()
    };
    let ms = Duration::from_millis;
    // Kenwood: dummy, over 200 ms (TS-590S) , PS1;, then the boot wait.
    let ts590 = waits("kenwood-ts-590sg");
    assert_eq!(ts590[0], (b";".to_vec(), ms(250)));
    assert_eq!(ts590[1].0, b"PS1;");
    assert_eq!(ts590.len(), 2);
    // TS-890S: about 100 ms.
    assert_eq!(waits("kenwood-ts-890s")[0], (b";".to_vec(), ms(150)));
    // Yaesu: dummy, between 1 and 2 seconds before PS1;, twice a second apart.
    let ft = waits("yaesu-ft-991a");
    assert_eq!(ft[0], (b";".to_vec(), ms(1100)));
    assert_eq!(ft.len(), 3);
    assert_eq!(ft[1], (b"PS1;".to_vec(), Duration::from_secs(1)));
    // FT-817: five dummy bytes that are not the LOCK ON block, then 0F.
    let legacy = waits("yaesu-ft-817");
    assert_eq!(legacy[0].0, [0xFF; 5]);
    assert_eq!(legacy[1].0, [0, 0, 0, 0, 0x0F]);
    // The TS-870S and TS-570 books give no wake time: the Kenwood default.
    for id in ["kenwood-ts-870s", "kenwood-ts-570d", "kenwood-ts-570s"] {
        assert_eq!(waits(id)[0], (b";".to_vec(), ms(250)), "{id}");
    }
}

/// Settled 2026-12-09: the TS-2000 (its book prints the digits reversed, Hamlib disagrees), FT-857D, FT-897D
/// and FT-897 (no power opcode in their charts) are documented unsupported and refuse both ways.
#[test]
fn the_documented_unsupported_radios_refuse_power_on_and_off() {
    for id in [
        "kenwood-ts-2000",
        "yaesu-ft-857d",
        "yaesu-ft-897d",
        "yaesu-ft-897",
    ] {
        let desc = shipped(id);
        let mut engine = engine_for(&desc).expect("engine");
        for on in [true, false] {
            assert!(engine.encode(&Op::SetPowerState(on)).is_err(), "{id}");
        }
        assert!(
            engine.encode_stages(&Op::SetPowerState(true)).is_err(),
            "{id}"
        );
        // A virtual rig built from the description does not take PS or the FT-817 opcode either.
        let mut rig = VirtualRig::from_description(&desc).expect("rig");
        for frame in [&b"PS0;"[..], &[0, 0, 0, 0, 0x8F][..]] {
            rig.feed(frame, NOW);
            assert!(rig.state().powered, "{id}");
        }
    }
}

// Tests [@ANCHOR: radioctl_virtual_feed_while_off]
#[test]
fn the_ic_7300_goes_off_and_wakes_on_the_guides_fe_run() {
    let desc = shipped("icom-ic-7300");
    let mut engine = CivEngine::new(desc.clone()).expect("engine");
    engine.set_line_baud(115_200);
    let mut rig = VirtualRig::from_description(&desc).expect("rig");
    let off = engine.encode(&Op::SetPowerState(false)).expect("off");
    assert_eq!(
        engine.feed(&rig.feed(&off.bytes, NOW), NOW),
        vec![Inbound::Ack]
    );
    assert!(!rig.state().powered);
    let wake = engine.encode(&Op::SetPowerState(true)).expect("on");
    assert_eq!(leading_fe(&wake.bytes), 150, "150 FE at 115200 bps");
    assert!(rig.feed(&wake.bytes[..100], NOW).is_empty());
    assert!(!rig.state().powered, "too few FE do not wake it");
    rig.feed(&wake.bytes, NOW);
    assert!(rig.state().powered);
}
