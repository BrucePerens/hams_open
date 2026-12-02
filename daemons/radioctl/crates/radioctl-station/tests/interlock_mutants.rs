// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tests written to kill the mutants (cargo-mutants, 2026-12-01) that the other tests let live in
//! the station's interlock: how a pulse is classed against the keyed state, the amplifier-powered
//! refusal, the "no power switch" refusal, and a keyed read taken from a cached PTT observation.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use radioctl_core::description::RigDescription;
use radioctl_core::rig::{spawn_current, RigOptions, TransmitPermit};
use radioctl_protocols::io::spawn_virtual_rig;
use radioctl_protocols::kenwood::KenwoodEngine;
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctl_station::channel::{BoxFuture, Switchboard, VirtualBank};
use radioctl_station::error::StationErrorKind;
use radioctl_station::model::{ChannelId, DeviceId, StationDef, Value};
use radioctl_station::station::{KeyState, KeyedSource, Station};
use tokio::runtime::Handle;

/// A keyed source the test flips: 0 unkeyed, 1 keyed, 2 unknown.
struct Key(AtomicU8);
impl KeyedSource for Key {
    fn name(&self) -> String {
        "rig".into()
    }
    fn key_state(&self) -> BoxFuture<'_, KeyState> {
        Box::pin(async move {
            match self.0.load(Ordering::SeqCst) {
                0 => KeyState::Unkeyed,
                1 => KeyState::Keyed,
                _ => KeyState::Unknown,
            }
        })
    }
}

fn ch(s: &str) -> ChannelId {
    ChannelId(s.into())
}
fn dev(s: &str) -> DeviceId {
    DeviceId(s.into())
}

fn world(toml: &str, state: u8) -> (Station, VirtualBank, Arc<Key>) {
    let def = StationDef::from_toml(toml).expect("def");
    let bank = VirtualBank::new();
    let mut b = Switchboard::new();
    for c in def.channels.clone() {
        b.add_channel(c, Arc::new(bank.clone())).expect("chan");
    }
    let key = Arc::new(Key(AtomicU8::new(state)));
    let station = Station::new(def, Arc::new(b), vec![key.clone()], None).expect("station");
    (station, bank, key)
}

const PULSES: &str = r#"
[[channels]]
id = "r_on"
type = "momentary"
driver = "bank"
line = 0
pulse_ms = 50
[[channels]]
id = "r_off"
type = "momentary"
driver = "bank"
line = 1
pulse_ms = 50
[[channels]]
id = "a_on"
type = "momentary"
driver = "bank"
line = 2
pulse_ms = 50
[[channels]]
id = "other"
type = "momentary"
driver = "bank"
line = 3
pulse_ms = 50
[[devices]]
id = "radio"
kind = "radio"
power = { source = "momentary", on = "r_on", off = "r_off" }
[[devices]]
id = "amp"
kind = "amplifier"
power = { source = "momentary", on = "a_on" }
"#;

// Tests [@ANCHOR: radioctl_station_station_classify_pulse]
// Tests [@ANCHOR: radioctl_station_station_pulse]
#[tokio::test(start_paused = true)]
async fn a_pulse_is_classed_by_its_line_against_a_keyed_or_unknown_state() {
    for state in [1u8, 2] {
        let (st, bank, _key) = world(PULSES, state);
        // a device's off line only stops RF; a radio's on line is an off radio: both pass
        st.pulse(&ch("r_off")).await.expect("off line passes");
        st.pulse(&ch("r_on")).await.expect("radio on passes");
        assert!(!bank.log().is_empty());
        let before = bank.log().len();
        // an amplifier's on line and any line that is no power line are RF path: refused
        for line in ["a_on", "other"] {
            let err = st.pulse(&ch(line)).await.expect_err("refused");
            let want = if state == 1 {
                StationErrorKind::Refused
            } else {
                StationErrorKind::KeyedUnknown
            };
            assert_eq!(err.kind, want, "{line} in state {state}");
        }
        assert_eq!(
            bank.log().len(),
            before,
            "a refused pulse reached the board"
        );
    }
}

const AMP: &str = r#"
[[channels]]
id = "amp_pwr"
type = "power"
driver = "bank"
line = 0
safe = "off"
[[channels]]
id = "amp_operate"
type = "amplifier"
device = "amp"
function = "operate"
driver = "bank"
line = 1
safe = "off"
[[channels]]
id = "amp_tune"
type = "amplifier"
device = "amp"
function = "tune"
pulse_ms = 50
driver = "bank"
line = 2
[[devices]]
id = "amp"
kind = "amplifier"
power = { source = "channel", channel = "amp_pwr" }
"#;

// Tests [@ANCHOR: radioctl_station_station_check_amp_powered]
// Tests [@ANCHOR: radioctl_station_station_check_operate]
#[tokio::test(start_paused = true)]
async fn operate_and_tune_are_refused_while_the_amplifier_is_not_known_powered() {
    let (st, bank, _key) = world(AMP, 0);
    let op = st.set_channel(&ch("amp_operate"), Value::On).await;
    assert_eq!(op.expect_err("unpowered").kind, StationErrorKind::Refused);
    let tune = st.pulse(&ch("amp_tune")).await;
    assert_eq!(tune.expect_err("unpowered").kind, StationErrorKind::Refused);
    assert!(bank.log().is_empty(), "nothing reached the board");
    st.power_on(&dev("amp")).await.expect("power on");
    st.set_channel(&ch("amp_operate"), Value::On)
        .await
        .expect("operate once powered");
    st.pulse(&ch("amp_tune")).await.expect("tune once powered");
}

const NO_SWITCH: &str = r#"
[[channels]]
id = "amp_pwr"
type = "power"
driver = "bank"
line = 0
safe = "off"
[[devices]]
id = "fixed"
kind = "radio"
power = { source = "always_on" }
[[devices]]
id = "amp"
kind = "amplifier"
power = { source = "channel", channel = "amp_pwr" }
depends_on = ["fixed"]
[[devices]]
id = "tuner"
kind = "tuner"
power = { source = "always_on" }
depends_on = ["amp"]
"#;

// Tests [@ANCHOR: radioctl_station_station_power_off]
#[tokio::test(start_paused = true)]
async fn power_off_refuses_the_target_with_no_switch_but_skips_dependents_with_none() {
    let (st, bank, _key) = world(NO_SWITCH, 1);
    // the always-on tuner depends on the amplifier: it is skipped, the amplifier goes off
    let done = st.power_off(&dev("amp")).await.expect("amp off");
    assert_eq!(done, vec![dev("amp")]);
    assert!(!bank.line(0));
    // the target itself has no power switch: refused, never reported as done
    let err = st.power_off(&dev("fixed")).await.expect_err("no switch");
    assert_eq!(err.kind, StationErrorKind::Refused);
    let err = st.power_off(&dev("tuner")).await.expect_err("no switch");
    assert_eq!(err.kind, StationErrorKind::Refused);
}

// Tests [@ANCHOR: radioctl_station_station_board]
#[tokio::test]
async fn the_station_hands_back_the_board_it_was_built_with() {
    let def = StationDef::from_toml(AMP).expect("def");
    let mut b = Switchboard::new();
    let bank = VirtualBank::new();
    for c in def.channels.clone() {
        b.add_channel(c, Arc::new(bank.clone())).expect("chan");
    }
    let board = Arc::new(b);
    let st = Station::new(def, board.clone(), vec![], None).expect("station");
    assert!(Arc::ptr_eq(st.board(), &board));
}

const ANT: &str =
    "[[channels]]\nid = \"ant\"\ntype = \"selector\"\nways = 2\ndriver = \"bank\"\nline = 0\n";

// Tests [@ANCHOR: radioctl_station_rig_key_state]
#[tokio::test]
async fn a_rig_with_no_ptt_readback_that_was_keyed_reads_keyed_from_its_cache() {
    // The TS-2000 cannot read PTT back: the keyed state comes from the cached observation.
    let desc = RigDescription::ts2000();
    let rig = VirtualRig::from_description(&desc).expect("rig");
    let (stream, _control) = spawn_virtual_rig(&Handle::current(), rig, std::time::Duration::ZERO);
    let handle = spawn_current(
        KenwoodEngine::new(desc).expect("engine"),
        stream,
        RigOptions::default(),
    )
    .expect("spawn");
    handle.open_transmit_gate(TransmitPermit::new("station interlock test"));
    handle.set_ptt(true).await.expect("key");
    assert_eq!(handle.key_state().await, KeyState::Keyed);

    let def = StationDef::from_toml(ANT).expect("def");
    let bank = VirtualBank::new();
    let mut b = Switchboard::new();
    for c in def.channels.clone() {
        b.add_channel(c, Arc::new(bank.clone())).expect("chan");
    }
    let src: Arc<dyn KeyedSource> = Arc::new(handle.clone());
    let st = Station::new(def, Arc::new(b), vec![src], None).expect("station");
    let err = st.select(&ch("ant"), 1).await.expect_err("keyed");
    assert_eq!(err.kind, StationErrorKind::Refused);
    assert!(bank.log().is_empty());
}
