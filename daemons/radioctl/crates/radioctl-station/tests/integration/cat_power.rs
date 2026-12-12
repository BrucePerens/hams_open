// SPDX-License-Identifier: AGPL-3.0-or-later
//! The power button of a radio with no power channel, switched over CAT through its rig actor, in
//! front of virtual rigs. The same interlock classes as a channel-powered radio apply: power-off
//! and power-on of a radio pass whatever the keyed state. A radio whose rig cannot be switched over
//! CAT still has no button. No hardware; nothing is keyed except the virtual rig, by the test.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::rig::RigOptions;
use radioctl_core::rigfile;
use radioctl_protocols::conformance::engine_for;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctl_station::actor_link::{ActorLinks, RigConnection, RigSpawner};
use radioctl_station::channel::{BoxFuture, Switchboard};
use radioctl_station::error::StationError;
use radioctl_station::lifecycle::{LifecycleTimes, RadioState};
use radioctl_station::manager::{Button, RadioLink, RadioManager};
use radioctl_station::model::{DeviceId, StationDef};
use radioctl_station::record::RecordStore;
use radioctl_station::station::Station;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const DEF: &str = r#"
[[devices]]
id = "ts590"
kind = "radio"
power = { source = "always_on" }
[[devices]]
id = "ic7100"
kind = "radio"
power = { source = "always_on" }
[[devices]]
id = "ic7300"
kind = "radio"
power = { source = "always_on" }
"#;

fn dev(s: &str) -> DeviceId {
    DeviceId(s.into())
}

fn shipped(id: &str) -> RigDescription {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../rigs")
        .join(format!("{id}.toml"));
    rigfile::parse(&std::fs::read_to_string(path).expect("read"))
        .expect("loads")
        .description
}

/// Spawns an actor on a virtual rig, keeping each rig's control for the test.
struct VirtualSpawner {
    rigs: Mutex<Vec<(DeviceId, VirtualRigControl)>>,
}

impl RigSpawner for VirtualSpawner {
    fn spawn(&self, radio: &DeviceId) -> BoxFuture<'_, Result<RigConnection, StationError>> {
        let radio = radio.clone();
        Box::pin(async move {
            let desc = shipped(match radio.0.as_str() {
                "ts590" => "kenwood-ts-590sg",
                "ic7300" => "icom-ic-7300",
                _ => "icom-ic-7100",
            });
            let rig = VirtualRig::from_description(&desc).expect("rig");
            let (stream, control) = spawn_virtual_rig(&Handle::current(), rig, Duration::ZERO);
            self.rigs.lock().unwrap().push((radio, control));
            let mut options = RigOptions::default();
            options.poll.enabled = false;
            options.default_timeout = Duration::from_secs(2);
            let handle = radioctl_core::rig::spawn(
                &Handle::current(),
                engine_for(&desc).expect("engine"),
                stream,
                options,
            )
            .expect("spawn");
            Ok(RigConnection {
                handle,
                watch: None,
            })
        })
    }
}

struct World {
    mgr: Arc<RadioManager>,
    spawner: Arc<VirtualSpawner>,
    links: Arc<ActorLinks>,
    monitor: JoinHandle<()>,
    path: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        self.monitor.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

impl World {
    fn control(&self, radio: &str) -> VirtualRigControl {
        self.spawner
            .rigs
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(d, _)| d.0 == radio)
            .map(|(_, c)| c.clone())
            .expect("the rig was spawned")
    }
}

fn world(name: &str) -> World {
    world_with(name, |l| l)
}

fn world_with(name: &str, wrap: impl FnOnce(Arc<ActorLinks>) -> Arc<dyn RadioLink>) -> World {
    // temp-dir-helper: `World` removes the file in its Drop, also while a failing test unwinds
    let path = std::env::temp_dir().join(format!("rs-cat-{name}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let def = StationDef::from_toml(DEF).expect("def");
    let spawner = Arc::new(VirtualSpawner {
        rigs: Mutex::new(Vec::new()),
    });
    let links = Arc::new(ActorLinks::new(spawner.clone()));
    let for_station = Arc::clone(&links);
    let station = Arc::new(
        Station::new(
            def,
            Arc::new(Switchboard::new()),
            vec![for_station.key_source(&dev("ts590"))],
            None,
        )
        .expect("station"),
    );
    let mgr = Arc::new(RadioManager::new(
        station,
        wrap(for_station),
        RecordStore::new(&path),
        Arc::new(|| 1_000),
        LifecycleTimes {
            boot_time: Duration::from_secs(5),
            boot_grace: Duration::from_secs(5),
            power_on_timeout: Duration::from_secs(5),
            degraded_timeout: Duration::from_secs(60),
        },
    ));
    let monitor = mgr.spawn_monitor(&Handle::current(), Duration::from_millis(40));
    World {
        mgr,
        spawner,
        links,
        monitor,
        path,
    }
}

async fn until(what: &str, mut check: impl FnMut() -> bool) {
    timeout(Duration::from_secs(20), async {
        while !check() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never happened: {what}"));
}

// Tests [@ANCHOR: radioctl_station_actorlink_cat_power]
// Tests [@ANCHOR: radioctl_station_actorlink_can_set_power]
// Tests [@ANCHOR: radioctl_station_actorlink_set_power]
// Tests [@ANCHOR: radioctl_station_station_cat_power]
// Tests [@ANCHOR: radioctl_station_station_power_on_cat]
// Tests [@ANCHOR: radioctl_station_station_power_on_inner]
// Tests [@ANCHOR: radioctl_station_station_power_off_cat]
// Tests [@ANCHOR: radioctl_station_station_power_off_inner]
// Tests [@ANCHOR: radioctl_station_manager_cat]
// Tests [@ANCHOR: radioctl_station_manager_set_cat_on]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_radio_with_no_power_channel_is_switched_over_cat_through_the_same_interlock() {
    let w = world("button");
    let id = dev("ts590");
    // The application opens a radio that has no power channel when it starts.
    w.links.connect(&id).await.expect("connect");
    until("the manager sees the radio up", || {
        w.mgr.state(&id) == Some(RadioState::Ready)
    })
    .await;
    let control = w.control("ts590");
    assert!(control.state().powered);

    // Keyed (a stuck microphone), then off: power-off is never refused for the keyed state and
    // the transmitter goes dark with the radio.
    control.front_panel(radioctl_protocols::virtual_rig::PanelChange::Ptt(true));
    let report = w.mgr.press(&id, Button::Off).await.expect("off");
    assert_eq!(report.powered_off, vec![id.clone()]);
    assert_eq!(report.state, RadioState::Off);
    // The press returns when the command is sent; the virtual rig applies it on its own thread (seen failing 6 in 24 under load).
    until("the rig has powered off and dropped PTT", || {
        !control.state().powered && !control.state().ptt
    })
    .await;
    // The link stays up (the serial port is still there) but the radio is Off: the commanded state
    // is the evidence, so the monitor does not flip it back to Ready.
    sleep(Duration::from_millis(400)).await;
    assert_eq!(w.mgr.state(&id), Some(RadioState::Off));

    // On: the wake sequence runs, the radio answers again, and the lifecycle follows to Ready.
    let report = w.mgr.press(&id, Button::On).await.expect("on");
    assert_eq!(report.state, RadioState::Ready);
    assert!(control.state().powered);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_radio_whose_rig_cannot_be_switched_over_cat_still_has_no_button() {
    let w = world("nocat");
    let id = dev("ic7100");
    // The application opens a radio that has no power channel when it starts.
    w.links.connect(&id).await.expect("connect");
    until("the manager sees the radio up", || {
        w.mgr.state(&id) == Some(RadioState::Ready)
    })
    .await;
    for button in [Button::Off, Button::On] {
        let err = w.mgr.press(&id, button).await.expect_err("no button");
        assert!(err.detail.contains("no power source"), "{}", err.detail);
    }
    assert!(w.control("ic7100").state().powered);
}

// Tests [@ANCHOR: radioctl_station_actorlink_set_power]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn power_on_of_a_keyed_radio_sends_no_wake_and_off_unkeys_first() {
    let w = world("keyed");
    let id = dev("ts590");
    w.links.connect(&id).await.expect("connect");
    until("up", || w.mgr.state(&id) == Some(RadioState::Ready)).await;
    let control = w.control("ts590");
    control.front_panel(radioctl_protocols::virtual_rig::PanelChange::Ptt(true));
    let before = control.bytes_received();
    let started = std::time::Instant::now();
    use radioctl_station::station::CatPower;
    w.links.set_power(&id, true).await.expect("on is a no-op");
    assert!(started.elapsed() < Duration::from_secs(2), "no wake waits");
    assert!(
        control.bytes_received() - before <= 3,
        "PS; only, no wake bytes"
    );
    assert!(control.state().ptt && control.state().powered);
    w.links.set_power(&id, false).await.expect("off");
    until("the radio is off", || !control.state().powered).await;
}

// Tests [@ANCHOR: radioctl_station_manager_tick]
// Tests [@ANCHOR: radioctl_station_manager_probe_cat_off]
// Tests [@ANCHOR: radioctl_station_actorlink_answers]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_radio_switched_on_by_hand_after_a_cat_off_is_ready_again() {
    let w = world("hand");
    let id = dev("ts590");
    w.links.connect(&id).await.expect("connect");
    until("up", || w.mgr.state(&id) == Some(RadioState::Ready)).await;
    w.mgr.press(&id, Button::Off).await.expect("off");
    assert_eq!(w.mgr.state(&id), Some(RadioState::Off));
    // The press returns when the off command is written, not when the virtual rig has read it: switching the rig on
    // by hand before then let the late off command turn it off again (seen under load).
    until("the rig went dark", || !w.control("ts590").state().powered).await;
    w.control("ts590")
        .front_panel(radioctl_protocols::virtual_rig::PanelChange::Power(true));
    until("the monitor sees it answering", || {
        w.mgr.state(&id) == Some(RadioState::Ready)
    })
    .await;
}

/// Wraps the real links and records when the manager asks the radio whether it answers and when the CAT on/off run.
struct Spy {
    inner: Arc<ActorLinks>,
    log: Mutex<Vec<(&'static str, std::time::Instant)>>,
    wake: Duration,
}

impl Spy {
    fn note(&self, what: &'static str) {
        self.log
            .lock()
            .unwrap()
            .push((what, std::time::Instant::now()));
    }
    fn at(&self, what: &str, nth: usize) -> Option<std::time::Instant> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|(w, _)| *w == what)
            .nth(nth)
            .map(|(_, t)| *t)
    }
}

impl RadioLink for Spy {
    fn cat_power(&self) -> Option<&dyn radioctl_station::station::CatPower> {
        Some(self)
    }
    fn link_up(&self, radio: &DeviceId) -> BoxFuture<'_, bool> {
        self.inner.link_up(radio)
    }
    fn present(&self, radio: &DeviceId) -> BoxFuture<'_, Option<bool>> {
        self.inner.present(radio)
    }
    fn connect(
        &self,
        radio: &DeviceId,
    ) -> BoxFuture<'_, Result<Option<radioctl_station::record::KnownState>, StationError>> {
        self.inner.connect(radio)
    }
}

impl radioctl_station::station::CatPower for Spy {
    fn can_set_power(&self, device: &DeviceId) -> bool {
        radioctl_station::station::CatPower::can_set_power(&*self.inner, device)
    }
    fn set_power(&self, device: &DeviceId, on: bool) -> BoxFuture<'_, Result<(), StationError>> {
        let device = device.clone();
        Box::pin(async move {
            self.note(if on { "on_start" } else { "off_start" });
            if on {
                sleep(self.wake).await;
            }
            let r = radioctl_station::station::CatPower::set_power(&*self.inner, &device, on).await;
            self.note(if on { "on_end" } else { "off_end" });
            r
        })
    }
    fn answers(&self, device: &DeviceId) -> BoxFuture<'_, bool> {
        self.note("answers");
        radioctl_station::station::CatPower::answers(&*self.inner, device)
    }
}

// Tests [@ANCHOR: radioctl_station_manager_probe_cat_off]
// Tests [@ANCHOR: radioctl_station_manager_hold_probe]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hand_on_probe_waits_after_the_off_and_is_silent_while_the_station_wakes_the_radio() {
    let spy_cell: Arc<Mutex<Option<Arc<Spy>>>> = Arc::new(Mutex::new(None));
    let cell = spy_cell.clone();
    let w = world_with("probe-race", move |l| {
        let spy = Arc::new(Spy {
            inner: l,
            log: Mutex::new(Vec::new()),
            wake: Duration::from_millis(3_500),
        });
        *cell.lock().unwrap() = Some(spy.clone());
        spy
    });
    let spy = spy_cell.lock().unwrap().clone().unwrap();
    let id = dev("ts590");
    w.links.connect(&id).await.expect("connect");
    until("up", || w.mgr.state(&id) == Some(RadioState::Ready)).await;
    w.mgr.press(&id, Button::Off).await.expect("off");
    sleep(Duration::from_millis(1_000)).await;
    // a radio that has just been told off may still answer for a moment: no probe in the first 2 s
    let off_end = spy.at("off_end", 0).expect("off ran");
    if let Some(p) = spy.at("answers", 0) {
        assert!(
            p.duration_since(off_end) >= Duration::from_millis(1_900),
            "probed {:?} after the off",
            p.duration_since(off_end)
        );
    }
    // while the wake runs (3.5 s here) nothing asks the radio anything
    let mgr = w.mgr.clone();
    let id2 = id.clone();
    let on = tokio::spawn(async move { mgr.press(&id2, Button::On).await });
    until("wake started", || spy.at("on_start", 0).is_some()).await;
    let start = spy.at("on_start", 0).unwrap();
    on.await.unwrap().expect("on");
    let end = spy.at("on_end", 0).expect("wake ended");
    let during = spy
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|(w, t)| *w == "answers" && *t > start && *t < end)
        .count();
    assert_eq!(
        during, 0,
        "the probe asked the radio during the wake sequence"
    );
}

// Tests [@ANCHOR: radioctl_station_manager_hold_probe]
// Tests [@ANCHOR: radioctl_station_manager_press_on]
// Tests [@ANCHOR: radioctl_station_probehold_drop]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_press_on_does_not_stop_the_hand_on_probe() {
    let w = world_with("probe-cancel", move |l| {
        Arc::new(Spy {
            inner: l,
            log: Mutex::new(Vec::new()),
            wake: Duration::from_millis(30_000),
        })
    });
    let id = dev("ts590");
    w.links.connect(&id).await.expect("connect");
    until("up", || w.mgr.state(&id) == Some(RadioState::Ready)).await;
    w.mgr.press(&id, Button::Off).await.expect("off");
    // the caller gives up on the press during the wake: the future is dropped
    let cancelled = timeout(Duration::from_millis(500), w.mgr.press(&id, Button::On)).await;
    assert!(cancelled.is_err(), "the press should still be waking");
    w.control("ts590")
        .front_panel(radioctl_protocols::virtual_rig::PanelChange::Power(true));
    until("the monitor sees the hand power-on", || {
        w.mgr.state(&id) == Some(RadioState::Ready)
    })
    .await;
}

// Tests [@ANCHOR: radioctl_station_actorlink_set_power]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn power_on_of_a_keyed_civ_radio_sends_no_wake_either() {
    let w = world("keyed_civ");
    let id = dev("ic7300");
    w.links.connect(&id).await.expect("connect");
    until("up", || w.mgr.state(&id) == Some(RadioState::Ready)).await;
    let control = w.control("ic7300");
    control.front_panel(radioctl_protocols::virtual_rig::PanelChange::Ptt(true));
    let before = control.bytes_received();
    let started = std::time::Instant::now();
    use radioctl_station::station::CatPower;
    w.links.set_power(&id, true).await.expect("on is a no-op");
    assert!(started.elapsed() < Duration::from_secs(2), "no wake waits");
    assert!(
        control.bytes_received() - before <= 12,
        "one frequency read only, no FE run"
    );
    assert!(control.state().ptt && control.state().powered);
}
