// SPDX-License-Identifier: AGPL-3.0-or-later
//! An RF-path switch and keying through radioctl never overlap: a slow relay driver (every write
//! takes 150 ms) is switched while a virtual IC-7300 is keyed through the open transmit gate (nothing
//! real transmits). Keying waits for the switch in flight; a rig keyed by something that bypasses
//! radioctl stops the switch before its next write.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::capability::{Capability, CapabilitySet};
use radioctl_core::description::RigDescription;
use radioctl_core::op::Op;
use radioctl_core::rig::{spawn_current, RigHandle, RigOptions, TransmitPermit};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::spawn_virtual_rig;
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctl_station::channel::{BoxFuture, ChannelDriver, Switchboard, VirtualBank};
use radioctl_station::error::{StationError, StationErrorKind};
use radioctl_station::model::{ChannelId, StationDef, Value};
use radioctl_station::station::{KeyState, KeyedSource, Station};
use tokio::runtime::Handle;

// One test at a time holds the process-wide switch lock (see the module).
#[path = "../src/test_serial.rs"]
mod test_serial;

const DEF: &str =
    "[[channels]]\nid = \"ant\"\ntype = \"selector\"\nways = 2\ndriver = \"bank\"\nline = 0\n";

/// A relay bank whose writes are slow; `at_write` runs when each write starts.
struct SlowBank {
    inner: VirtualBank,
    at_write: Box<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>,
    keyed_at_write: Mutex<Vec<bool>>,
    rig: RigHandle,
}

impl ChannelDriver for SlowBank {
    fn write_line(&self, line: u32, on: bool) -> BoxFuture<'_, Result<(), StationError>> {
        Box::pin(async move {
            let keyed = self.rig.key_state().await == KeyState::Keyed;
            self.keyed_at_write.lock().expect("lock").push(keyed);
            (self.at_write)().await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            self.inner.write_line(line, on).await
        })
    }
    fn read_line(&self, line: u32) -> BoxFuture<'_, Result<bool, StationError>> {
        self.inner.read_line(line)
    }
    fn can_read_back(&self) -> bool {
        self.inner.can_read_back()
    }
}

fn virtual_ic7300() -> RigHandle {
    virtual_ic7300_with(RigOptions::default())
}

fn virtual_ic7300_with(options: RigOptions) -> RigHandle {
    let mut desc = RigDescription::ic7300();
    // The keyer speed is a level.
    let mut caps: Vec<Capability> = desc.capabilities.iter().collect();
    caps.push(Capability::Levels);
    desc.capabilities = CapabilitySet::of(&caps);
    let rig = VirtualRig::from_description(&desc).expect("rig");
    let (stream, _control) = spawn_virtual_rig(&Handle::current(), rig, Duration::ZERO);
    let handle =
        spawn_current(CivEngine::new(desc).expect("engine"), stream, options).expect("spawn");
    handle.open_transmit_gate(TransmitPermit::new("switch vs keying test"));
    handle
}

fn station(driver: Arc<dyn ChannelDriver>, keyed: Vec<Arc<dyn KeyedSource>>) -> Arc<Station> {
    let def = StationDef::from_toml(DEF).expect("def");
    let mut board = Switchboard::new();
    for c in def.channels.clone() {
        board.add_channel(c, Arc::clone(&driver)).expect("channel");
    }
    Arc::new(Station::new(def, Arc::new(board), keyed, None).expect("station"))
}

fn ant() -> ChannelId {
    ChannelId("ant".into())
}

// Tests [@ANCHOR: radioctl_core_tx_switch_keying]
// Tests [@ANCHOR: radioctl_core_tx_switch_switching]
// Tests [@ANCHOR: radioctl_station_station_select]
// Tests [@ANCHOR: radioctl_station_board_set_checked]
// Tests [@ANCHOR: radioctl_station_board_write]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keying_through_radioctl_waits_for_a_switch_in_flight() {
    let _serial = test_serial::hold();
    let rig = virtual_ic7300();
    let started = Arc::new(tokio::sync::Notify::new());
    let bank = Arc::new(SlowBank {
        inner: VirtualBank::new(),
        at_write: {
            let started = Arc::clone(&started);
            Box::new(move || {
                started.notify_one();
                Box::pin(async {})
            })
        },
        keyed_at_write: Mutex::new(Vec::new()),
        rig: rig.clone(),
    });
    let src: Arc<dyn KeyedSource> = Arc::new(rig.clone());
    let station = station(bank.clone(), vec![src]);

    let switching = {
        let station = Arc::clone(&station);
        tokio::spawn(async move {
            station.select(&ant(), 2).await.expect("select");
            tokio::time::Instant::now()
        })
    };
    started.notified().await;
    // The switch has its first write in flight: software keying must wait for all of it.
    let keyed_at = {
        let rig = rig.clone();
        tokio::spawn(async move {
            rig.set_ptt(true).await.expect("key");
            tokio::time::Instant::now()
        })
    };
    let switched_at = switching.await.expect("switch");
    let keyed_at = keyed_at.await.expect("key task");
    assert!(
        keyed_at >= switched_at,
        "keyed while the switch was in flight"
    );
    let seen = bank.keyed_at_write.lock().expect("lock").clone();
    assert!(
        seen.len() >= 2 && seen.iter().all(|k| !k),
        "a relay was written while keyed: {seen:?}"
    );
    rig.set_ptt(false).await.expect("unkey");
}

/// A keyed source something else flips: a hardware PTT line the software cannot hold off.
struct Hardware(AtomicU8);
impl KeyedSource for Hardware {
    fn name(&self) -> String {
        "hardware ptt".into()
    }
    fn key_state(&self) -> BoxFuture<'_, KeyState> {
        Box::pin(async move {
            if self.0.load(Ordering::SeqCst) == 0 {
                KeyState::Unkeyed
            } else {
                KeyState::Keyed
            }
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rig_keyed_by_hardware_mid_switch_stops_it_before_the_next_write() {
    let _serial = test_serial::hold();
    let rig = virtual_ic7300();
    let hardware = Arc::new(Hardware(AtomicU8::new(0)));
    let flag = Arc::clone(&hardware);
    let bank = Arc::new(SlowBank {
        inner: VirtualBank::new(),
        // keys during the first (slow) write
        at_write: Box::new(move || {
            let flag = Arc::clone(&flag);
            Box::pin(async move {
                flag.0.store(1, Ordering::SeqCst);
            })
        }),
        keyed_at_write: Mutex::new(Vec::new()),
        rig,
    });
    let keyed: Vec<Arc<dyn KeyedSource>> = vec![hardware.clone()];
    let station = station(bank.clone(), keyed);
    // Way 1 is closed first so that selecting way 2 has a way to open and a way to close.
    let err = station
        .select(&ant(), 2)
        .await
        .expect_err("keyed mid switch");
    assert_eq!(err.kind, StationErrorKind::Refused);
    // The first write was already under way when the keying began; no further write was made.
    assert_eq!(bank.inner.log().len(), 1, "{:?}", bank.inner.log());
    assert_ne!(
        station.board().known(&ant()).expect("known"),
        Some(Value::Port(2))
    );
}

/// A 100 WPM keyer and a short hang: one character is estimated at 22 dits of 12 ms plus 300 ms.
fn fast_cw_rig() -> RigHandle {
    virtual_ic7300_with(RigOptions {
        cw_wpm: 100,
        cw_hang: Duration::from_millis(300),
        ..RigOptions::default()
    })
}

const CW_ESTIMATE: Duration = Duration::from_millis(22 * 12 + 300);

// Tests [@ANCHOR: radioctl_core_rig_cw_duration]
#[test]
fn the_cw_estimate_charges_the_longest_character_at_the_configured_speed() {
    use radioctl_core::rig::cw_duration;
    assert_eq!(
        cw_duration("E", 100, Duration::from_millis(300)),
        CW_ESTIMATE
    );
    assert_eq!(
        cw_duration("CQ", 5, Duration::from_secs(1)),
        Duration::from_millis(2 * 22 * 240 + 1000)
    );
    assert_eq!(cw_duration("", 5, Duration::ZERO), Duration::ZERO);
    // A speed of zero cannot divide.
    assert!(cw_duration("E", 0, Duration::ZERO) > Duration::ZERO);
}

// Tests [@ANCHOR: radioctl_core_handle_run]
// Tests [@ANCHOR: radioctl_core_tx_switch_keying]
// Tests [@ANCHOR: radioctl_station_station_select]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_right_after_send_cw_waits_for_the_whole_text() {
    let _serial = test_serial::hold();
    let rig = fast_cw_rig();
    let bank = Arc::new(SlowBank {
        inner: VirtualBank::new(),
        at_write: Box::new(|| Box::pin(async {})),
        keyed_at_write: Mutex::new(Vec::new()),
        rig: rig.clone(),
    });
    let station = station(bank.clone(), vec![Arc::new(rig.clone())]);
    rig.execute(Op::SendCw("E".into())).await.expect("send cw");
    let sent = tokio::time::Instant::now();
    // The rig has answered, but the text is still going out: the switch must not start yet.
    station.select(&ant(), 2).await.expect("select");
    assert!(
        sent.elapsed() >= CW_ESTIMATE - Duration::from_millis(20),
        "switched {:?} after the CW was accepted",
        sent.elapsed()
    );
    // Once the text is over the lock is free again.
    let again = tokio::time::Instant::now();
    station.select(&ant(), 1).await.expect("select after cw");
    assert!(again.elapsed() < CW_ESTIMATE);
}

// Tests [@ANCHOR: radioctl_core_handle_cw_wpm]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyer_set_slower_than_the_configured_speed_lengthens_the_hold() {
    use radioctl_core::units::Level;
    let _serial = test_serial::hold();
    let rig = fast_cw_rig();
    let station = station(Arc::new(VirtualBank::new()), vec![Arc::new(rig.clone())]);
    // 12 WPM is a dit of 100 ms: one character is estimated at 2200 ms plus 300 ms.
    rig.execute(Op::SetLevel(Level::KeyerSpeed, 12))
        .await
        .expect("keyer speed");
    rig.execute(Op::SendCw("E".into())).await.expect("send cw");
    let sent = tokio::time::Instant::now();
    station.select(&ant(), 2).await.expect("select");
    assert!(
        sent.elapsed() >= Duration::from_millis(2400),
        "switched {:?} after the CW was accepted",
        sent.elapsed()
    );
}

// Tests [@ANCHOR: radioctl_core_handle_run]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_cw_gives_the_lock_back_at_once() {
    let _serial = test_serial::hold();
    let rig = virtual_ic7300_with(RigOptions {
        cw_wpm: 5,
        ..RigOptions::default()
    });
    let station = station(Arc::new(VirtualBank::new()), vec![Arc::new(rig.clone())]);
    rig.execute(Op::SendCw("CQ".into())).await.expect("send cw");
    rig.execute(Op::StopCw).await.expect("stop cw");
    let started = tokio::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(5), station.select(&ant(), 2))
        .await
        .expect("held after stop")
        .expect("select");
    assert!(started.elapsed() < Duration::from_secs(2));
}

// Tests [@ANCHOR: radioctl_core_handle_run]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_cw_whose_caller_gave_up_still_holds_the_lock_until_the_rig_answers() {
    let _serial = test_serial::hold();
    let desc = RigDescription::ic7300();
    let rig_model = VirtualRig::from_description(&desc).expect("rig");
    // The rig answers 400 ms after it is asked.
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig_model, Duration::ZERO);
    let rig = spawn_current(
        CivEngine::new(desc).expect("engine"),
        stream,
        RigOptions {
            cw_wpm: 100,
            cw_hang: Duration::from_millis(300),
            ..RigOptions::default()
        },
    )
    .expect("spawn");
    rig.open_transmit_gate(TransmitPermit::new("cancelled send cw test"));
    let station = station(Arc::new(VirtualBank::new()), Vec::new());
    // No keyed source: only the lock can hold the switch.
    // Let the rig's transmit state be read (a first SendCw reads it before it is queued).
    rig.active_tx_frequency(radioctl_core::rig::Freshness::Fresh)
        .await
        .expect("tx frequency");
    control.set_reply_delay(Duration::from_millis(400));
    // The caller (a client that hung up) stops waiting after 200 ms: the text is queued and the
    // rig's answer is not yet in.
    let given_up = tokio::time::timeout(
        Duration::from_millis(200),
        rig.execute(Op::SendCw("E".into())),
    )
    .await;
    assert!(given_up.is_err(), "the caller should have given up");
    let gave_up = tokio::time::Instant::now();
    station.select(&ant(), 2).await.expect("select");
    // The rig answers about 200 ms from now, and the text lasts CW_ESTIMATE after that.
    assert!(
        gave_up.elapsed() >= Duration::from_millis(150),
        "switched {:?} after the caller gave up, with the text still queued",
        gave_up.elapsed()
    );
}

const DEF_RELAYS: &str = r#"
[[channels]]
id = "btn"
type = "momentary"
pulse_ms = 10
driver = "bank"
line = 1
[[channels]]
id = "amp_pwr"
type = "power"
driver = "bank"
line = 2
safe = "off"
[[devices]]
id = "amp"
kind = "amplifier"
power = { source = "channel", channel = "amp_pwr" }
"#;

fn relay_station() -> Arc<Station> {
    let def = StationDef::from_toml(DEF_RELAYS).expect("def");
    let driver: Arc<dyn ChannelDriver> = Arc::new(VirtualBank::new());
    let mut board = Switchboard::new();
    for c in def.channels.clone() {
        board.add_channel(c, Arc::clone(&driver)).expect("channel");
    }
    Arc::new(Station::new(def, Arc::new(board), Vec::new(), None).expect("station"))
}

// Tests [@ANCHOR: radioctl_station_station_pulse]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_rf_path_pulse_waits_for_a_command_that_is_keying() {
    let _serial = test_serial::hold();
    let station = relay_station();
    let keying = radioctl_core::tx_switch::keying().await;
    let waited = tokio::time::timeout(
        Duration::from_millis(300),
        station.pulse(&ChannelId("btn".into())),
    )
    .await;
    assert!(
        waited.is_err(),
        "pulsed a relay while keying through radioctl"
    );
    drop(keying);
    station
        .pulse(&ChannelId("btn".into()))
        .await
        .expect("pulse once keying is over");
}

// Tests [@ANCHOR: radioctl_station_station_power_on]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn powering_on_an_amplifier_waits_for_a_command_that_is_keying() {
    let _serial = test_serial::hold();
    let station = relay_station();
    let keying = radioctl_core::tx_switch::keying().await;
    let waited = tokio::time::timeout(
        Duration::from_millis(300),
        station.power_on(&radioctl_station::model::DeviceId("amp".into())),
    )
    .await;
    assert!(
        waited.is_err(),
        "powered an amplifier while keying through radioctl"
    );
    drop(keying);
    station
        .power_on(&radioctl_station::model::DeviceId("amp".into()))
        .await
        .expect("power on once keying is over");
}

// Tests [@ANCHOR: radioctl_core_handle_run]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_cw_accepted_before_a_send_cw_does_not_end_that_texts_hold() {
    let _serial = test_serial::hold();
    let desc = RigDescription::ic7300();
    let rig_model = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig_model, Duration::ZERO);
    let rig = spawn_current(
        CivEngine::new(desc).expect("engine"),
        stream,
        RigOptions {
            cw_wpm: 100,
            cw_hang: Duration::from_millis(300),
            ..RigOptions::default()
        },
    )
    .expect("spawn");
    rig.open_transmit_gate(TransmitPermit::new("stop before send cw test"));
    let station = station(Arc::new(VirtualBank::new()), Vec::new());
    rig.active_tx_frequency(radioctl_core::rig::Freshness::Fresh)
        .await
        .expect("tx frequency");
    control.set_reply_delay(Duration::from_millis(300));
    // A command is in flight; the text queues behind it; a stop (which jumps the queue and
    // preempts the one in flight) is accepted before the text is even sent.
    let busy = {
        let rig = rig.clone();
        tokio::spawn(async move { rig.execute(Op::GetMode).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let text = {
        let rig = rig.clone();
        tokio::spawn(async move { rig.execute(Op::SendCw("E".into())).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    rig.execute(Op::StopCw).await.expect("stop cw");
    let _ = busy.await;
    text.await.expect("join").expect("send cw");
    let answered = tokio::time::Instant::now();
    // The stop came before the text: the text is on the air and the lock must be held for it.
    station.select(&ant(), 2).await.expect("select");
    assert!(
        answered.elapsed() >= CW_ESTIMATE - Duration::from_millis(50),
        "switched {:?} after the text was accepted; an earlier stop ended its hold",
        answered.elapsed()
    );
}

// Tests [@ANCHOR: radioctl_core_handle_run]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_cw_that_timed_out_still_holds_the_lock_for_the_estimate() {
    let _serial = test_serial::hold();
    let desc = RigDescription::ic7300();
    let rig_model = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig_model, Duration::ZERO);
    let rig = spawn_current(
        CivEngine::new(desc).expect("engine"),
        stream,
        RigOptions {
            cw_wpm: 100,
            cw_hang: Duration::from_millis(300),
            ..RigOptions::default()
        },
    )
    .expect("spawn");
    rig.open_transmit_gate(TransmitPermit::new("timed out send cw test"));
    // No keyed source: only the lock can hold the switch.
    let station = station(Arc::new(VirtualBank::new()), Vec::new());
    rig.active_tx_frequency(radioctl_core::rig::Freshness::Fresh)
        .await
        .expect("tx frequency");
    // The rig takes far longer than the command's deadline to answer: the text may be buffered.
    control.set_reply_delay(Duration::from_secs(5));
    let reply = rig
        .execute_within(Op::SendCw("E".into()), Duration::from_millis(200))
        .await;
    assert!(reply.is_err(), "the send should have timed out: {reply:?}");
    let failed = tokio::time::Instant::now();
    station.select(&ant(), 2).await.expect("select");
    assert!(
        failed.elapsed() >= CW_ESTIMATE - Duration::from_millis(50),
        "switched {:?} after a SendCw timed out, the text maybe on the air",
        failed.elapsed()
    );
}
