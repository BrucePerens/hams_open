// SPDX-License-Identifier: AGPL-3.0-or-later
//! The amplifier key line of the CM6646 interface follows one rig's keying: asserted before the
//! rig is keyed, released only after the rig is unkeyed. Virtual rig and virtual interface; nothing
//! real transmits.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::capability::{Capability, CapabilitySet};
use radioctl_core::description::RigDescription;
use radioctl_core::error::{ErrorKind, RigError};
use radioctl_core::keyer::AmpKey;
use radioctl_core::op::Op;
use radioctl_core::rig::{spawn_current, RigHandle, RigOptions, TransmitPermit};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctl_station::channel::{BoxFuture, Switchboard};
use radioctl_station::cm6646::{Cm6646Bank, HidGpio, VirtualHidGpio};
use radioctl_station::error::{StationError, StationErrorKind};
use radioctl_station::model::{ChannelId, KeyTiming, StationDef};
use tokio::runtime::Handle;

use crate::test_serial;

const DEF: &str = "[[channels]]\nid = \"amp_key\"\ntype = \"ptt\"\nmax_on_ms = 180000\n\
                   safe = \"off\"\ndriver = \"cm6646\"\nline = 3\n";

/// Records every call with whether the virtual rig was keyed at that moment, then forwards it.
struct Recorder {
    inner: Arc<dyn AmpKey>,
    control: Mutex<Option<VirtualRigControl>>,
    log: Mutex<Vec<(bool, bool)>>,
}

impl AmpKey for Recorder {
    fn set_key(&self, on: bool) -> BoxFuture<'_, Result<(), RigError>> {
        let keyed = self
            .control
            .lock()
            .expect("lock")
            .as_ref()
            .is_some_and(|c| c.state().ptt);
        self.log.lock().expect("lock").push((on, keyed));
        self.inner.set_key(on)
    }
}

struct Setup {
    rig: RigHandle,
    gpio: Arc<VirtualHidGpio>,
    recorder: Arc<Recorder>,
}

fn setup(options: RigOptions, open_gate: bool) -> Setup {
    let gpio = Arc::new(VirtualHidGpio::default());
    let mut board = Switchboard::new();
    let def = StationDef::from_toml(DEF).expect("def");
    for c in def.channels {
        board
            .add_channel(c, Arc::new(Cm6646Bank::new(gpio.clone())))
            .expect("channel");
    }
    let recorder = Arc::new(Recorder {
        inner: board
            .amp_key(&ChannelId("amp_key".into()))
            .expect("amp key"),
        control: Mutex::new(None),
        log: Mutex::new(Vec::new()),
    });
    let mut desc = RigDescription::ic7300();
    let mut caps: Vec<Capability> = desc.capabilities.iter().collect();
    caps.push(Capability::Levels);
    desc.capabilities = CapabilitySet::of(&caps);
    let rig = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig, Duration::ZERO);
    *recorder.control.lock().expect("lock") = Some(control);
    let handle = spawn_current(
        CivEngine::new(desc).expect("engine"),
        stream,
        RigOptions {
            amp_key: Some(recorder.clone()),
            ..options
        },
    )
    .expect("spawn");
    if open_gate {
        handle.open_transmit_gate(TransmitPermit::new("amp key test"));
    }
    Setup {
        rig: handle,
        gpio,
        recorder,
    }
}

const AMP: u8 = 1 << 3;

// Tests [@ANCHOR: radioctl_core_amp_key]
// Tests [@ANCHOR: radioctl_core_handle_run]
// Tests [@ANCHOR: radioctl_core_rig_release_amp_key]
// Tests [@ANCHOR: radioctl_station_board_amp_key]
// Tests [@ANCHOR: radioctl_station_channel_amp_key]
// Tests [@ANCHOR: radioctl_station_cm6646_bank]
// Tests [@ANCHOR: radioctl_station_cm6646_write_line]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_amp_key_goes_up_before_the_rig_keys_and_down_after_it_unkeys() {
    let _serial = test_serial::hold();
    let s = setup(RigOptions::default(), true);
    s.rig.set_ptt(true).await.expect("key");
    assert_eq!(s.gpio.levels(), AMP, "the amplifier is keyed with the rig");
    s.rig.set_ptt(false).await.expect("unkey");
    assert_eq!(s.gpio.levels(), 0, "the amplifier is released with the rig");
    // (asserted, rig keyed at that moment): up while the rig was still unkeyed, down when it no
    // longer was.
    let log = s.recorder.log.lock().expect("lock").clone();
    assert_eq!(log, vec![(true, false), (false, false)], "{log:?}");
    // Only line 3 was ever written.
    assert!(s.gpio.writes().iter().all(|(mask, _)| *mask == AMP));
}

// Tests [@ANCHOR: radioctl_core_handle_run]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_gate_refuses_the_key_and_leaves_the_amplifier_alone() {
    let _serial = test_serial::hold();
    let s = setup(RigOptions::default(), false);
    let err = s.rig.set_ptt(true).await.expect_err("gate closed");
    assert_eq!(err.kind, ErrorKind::TransmitGateClosed);
    assert!(s.gpio.writes().is_empty(), "{:?}", s.gpio.writes());
}

struct Failing;
impl HidGpio for Failing {
    fn write_gpio(&self, _: u8, _: u8) -> Result<(), StationError> {
        Err(StationError::new(StationErrorKind::Driver, "usb gone"))
    }
}

// Tests [@ANCHOR: radioctl_core_handle_run]
// Tests [@ANCHOR: radioctl_station_channel_amp_key]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_amp_key_that_cannot_be_asserted_stops_the_rig_from_keying() {
    let _serial = test_serial::hold();
    let mut board = Switchboard::new();
    for c in StationDef::from_toml(DEF).expect("def").channels {
        board
            .add_channel(c, Arc::new(Cm6646Bank::new(Arc::new(Failing))))
            .expect("channel");
    }
    let amp = board
        .amp_key(&ChannelId("amp_key".into()))
        .expect("amp key");
    let mut desc = RigDescription::ic7300();
    let caps: Vec<Capability> = desc.capabilities.iter().collect();
    desc.capabilities = CapabilitySet::of(&caps);
    let rig = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig, Duration::ZERO);
    let handle = spawn_current(
        CivEngine::new(desc).expect("engine"),
        stream,
        RigOptions {
            amp_key: Some(amp),
            ..RigOptions::default()
        },
    )
    .expect("spawn");
    handle.open_transmit_gate(TransmitPermit::new("amp key test"));
    handle.set_ptt(true).await.expect_err("no amp key, no RF");
    assert!(
        !control.state().ptt,
        "the rig was keyed without its amplifier key"
    );
}

// Tests [@ANCHOR: radioctl_core_handle_run]
// Tests [@ANCHOR: radioctl_core_rig_release_amp_key]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_cw_holds_the_amp_key_for_the_text_and_then_releases_it() {
    let _serial = test_serial::hold();
    let s = setup(
        RigOptions {
            cw_wpm: 100,
            cw_hang: Duration::from_millis(300),
            ..RigOptions::default()
        },
        true,
    );
    s.rig.execute(Op::SendCw("E".into())).await.expect("cw");
    assert_eq!(s.gpio.levels(), AMP, "keyed while the text goes out");
    tokio::time::sleep(Duration::from_millis(22 * 12 + 300 + 200)).await;
    assert_eq!(s.gpio.levels(), 0, "released after the text");
}

// Tests [@ANCHOR: radioctl_core_actor_watchdog_fire]
// Tests [@ANCHOR: radioctl_core_rig_release_amp_key]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_actors_own_unkey_releases_the_amp_key_after_the_rig_is_unkeyed() {
    let _serial = test_serial::hold();
    let s = setup(
        RigOptions {
            max_transmit: Duration::from_millis(300),
            ..RigOptions::default()
        },
        true,
    );
    s.rig.set_ptt(true).await.expect("key");
    assert_eq!(s.gpio.levels(), AMP);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(
        s.gpio.levels(),
        0,
        "the watchdog's unkey released the amplifier"
    );
    let log = s.recorder.log.lock().expect("lock").clone();
    assert_eq!(
        log.last(),
        Some(&(false, false)),
        "released with the rig unkeyed: {log:?}"
    );
}

// Tests [@ANCHOR: radioctl_station_model_key_timing]
#[test]
fn a_ptt_channel_is_immediate_unless_told_otherwise() {
    let def = StationDef::from_toml(DEF).expect("def");
    match def.channels[0].kind {
        radioctl_station::model::ChannelKind::Ptt { timing, .. } => {
            assert_eq!(timing, KeyTiming::Immediate)
        }
        ref other => panic!("{other:?}"),
    }
}

// Tests [@ANCHOR: radioctl_station_cm6646_bank_set]
// Tests [@ANCHOR: radioctl_station_cm6646_bank_new]
// Tests [@ANCHOR: radioctl_station_cm6646_virtual_write_gpio]
// Tests [@ANCHOR: radioctl_station_cm6646_virtual_device]
// Tests [@ANCHOR: radioctl_station_cm6646_read_line]
#[tokio::test]
async fn the_bank_refuses_a_line_the_chip_does_not_have() {
    use radioctl_station::channel::ChannelDriver;
    let bank = Cm6646Bank::new(Arc::new(VirtualHidGpio::default()));
    let err = bank.write_line(7, true).await.expect_err("seven lines");
    assert_eq!(err.kind, StationErrorKind::Config);
    bank.write_line(6, true).await.expect("line 6");
    assert!(bank.read_line(6).await.expect("read"));
}

// Tests [@ANCHOR: radioctl_station_cm6646_hidraw_report]
// Tests [@ANCHOR: radioctl_station_cm6646_hidraw]
// Tests [@ANCHOR: radioctl_station_cm6646_hidraw_open]
// Tests [@ANCHOR: radioctl_station_cm6646_hidraw_write_gpio]
#[test]
fn the_hidraw_device_writes_the_cm108_family_report_and_refuses_lines_it_cannot_reach() {
    use radioctl_station::cm6646::{hidraw_report, HidrawGpio};
    assert_eq!(hidraw_report(0b0100, 0b0100).expect("on"), [0, 0, 4, 4, 0]);
    assert_eq!(hidraw_report(0b0100, 0).expect("off"), [0, 0, 0, 4, 0]);
    // A level bit outside the mask is not driven.
    assert_eq!(
        hidraw_report(0b0001, 0b1111).expect("masked"),
        [0, 0, 1, 1, 0]
    );
    assert!(hidraw_report(0b1_0000, 0b1_0000).is_err());
    // A regular file stands in for the node (the test never opens a real device).
    // The guard removes the file when dropped, including while a failing test unwinds.
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            std::fs::remove_file(&self.0).ok();
        }
    }
    // temp-dir-helper: removed by Scratch::drop
    let scratch = Scratch(std::env::temp_dir().join(format!("hidraw-test-{}", std::process::id())));
    let path = scratch.0.clone();
    std::fs::write(&path, b"").expect("create");
    let dev = HidrawGpio::open(&path).expect("open");
    dev.write_gpio(0b0010, 0b0010).expect("on");
    dev.write_gpio(0b0010, 0).expect("off");
    assert!(dev.write_gpio(0b0100_0000, 0).is_err());
    let bytes = std::fs::read(&path).expect("read");
    assert_eq!(bytes, [0, 0, 2, 2, 0, 0, 0, 0, 2, 0]);
    assert!(HidrawGpio::open(std::path::Path::new("/nonexistent/hidraw9")).is_err());
}
