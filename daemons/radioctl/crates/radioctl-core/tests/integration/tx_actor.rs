// SPDX-License-Identifier: AGPL-3.0-or-later
//! The transmit actor against a virtual rig, a fake policy and a fake antenna-switch owner. Time is paused.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::error::ErrorKind;
use radioctl_core::op::Op;
use radioctl_core::poll::PollConfig;
use radioctl_core::rig::{spawn_current, RigHandle, RigOptions, TransmitPermit};
use radioctl_core::tx_actor::{
    spawn, spawn_with, KeyState, LeaseClient, NoLease, Timing, TxHandle, TxPolicy,
};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::{PanelChange, VirtualRig};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::sleep;

fn rig() -> (RigHandle, VirtualRigControl) {
    let desc = RigDescription::ic7300();
    let v = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), v, Duration::ZERO);
    let options = RigOptions {
        poll: PollConfig {
            enabled: false,
            ..PollConfig::default()
        },
        ..RigOptions::default()
    };
    let handle =
        spawn_current(CivEngine::new(desc).expect("engine"), stream, options).expect("spawn");
    handle.open_transmit_gate(TransmitPermit::new("tx actor test"));
    (handle, control)
}

#[derive(Clone, Default)]
struct Policy {
    refuse_key: Arc<AtomicBool>,
    refuse_recheck: Arc<AtomicBool>,
    checks: Arc<AtomicU64>,
}

impl TxPolicy for Policy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        if self.refuse_key.load(Ordering::SeqCst) {
            Err("band closed".into())
        } else {
            Ok(())
        }
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        if self.refuse_recheck.load(Ordering::SeqCst) {
            Err("duty".into())
        } else {
            Ok(())
        }
    }
}

/// A switch owner that logs every call and can hold a grant back.
#[derive(Clone, Default)]
struct Lease {
    log: Arc<Mutex<Vec<String>>>,
    deny: Arc<AtomicBool>,
    hold: Arc<AtomicBool>,
    release_hold: Arc<Notify>,
}

impl Lease {
    fn log(&self) -> Vec<String> {
        self.log.lock().expect("log").clone()
    }
}

impl LeaseClient for Lease {
    async fn acquire(&self, nonce: u64) -> Result<(), String> {
        self.log
            .lock()
            .expect("log")
            .push(format!("acquire {nonce}"));
        if self.hold.load(Ordering::SeqCst) {
            self.release_hold.notified().await;
        }
        if self.deny.load(Ordering::SeqCst) {
            return Err("switch moving".into());
        }
        Ok(())
    }
    async fn release(&self, nonce: u64) {
        self.log
            .lock()
            .expect("log")
            .push(format!("release {nonce}"));
    }
}

/// A rig whose replies take 20 ms (well inside its reply timeout), so a read is in flight long enough to be abandoned.
fn slow_actor() -> (TxHandle, RigHandle, VirtualRigControl) {
    let desc = RigDescription::ic7300();
    let v = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), v, Duration::from_millis(20));
    let options = RigOptions {
        poll: PollConfig {
            enabled: false,
            ..PollConfig::default()
        },
        ..RigOptions::default()
    };
    let rig = spawn_current(CivEngine::new(desc).expect("engine"), stream, options).expect("spawn");
    rig.open_transmit_gate(TransmitPermit::new("tx actor test"));
    let tx = spawn(
        rig.clone(),
        Policy::default(),
        Lease::default(),
        Duration::from_secs(10),
    );
    (tx, rig, control)
}

// Tests [@ANCHOR: radioctl_core_tx_actor_try_off]
#[tokio::test(start_paused = true)]
async fn a_read_back_abandoned_for_an_emergency_command_is_read_again_not_counted_unconfirmed() {
    // Every moment of the off's own write and read-back at which an emergency command (an emergency path's stop-CW) can arrive.
    for after_ms in (0..80).step_by(2) {
        let (tx, rig, control) = slow_actor();
        tx.key().await.expect("keyed");
        let off = {
            let tx = tx.clone();
            tokio::spawn(async move { tx.unkey().await })
        };
        sleep(Duration::from_millis(after_ms)).await;
        rig.execute(Op::StopCw).await.expect("the emergency stop");
        off.await
            .expect("task")
            .unwrap_or_else(|e| panic!("{after_ms} ms: {e}"));
        assert!(!control.state().ptt);
        tx.key()
            .await
            .unwrap_or_else(|e| panic!("{after_ms} ms: the next key-on: {e}"));
        tx.unkey().await.expect("off");
    }
}

async fn settle() {
    sleep(Duration::from_millis(50)).await;
}

fn actor(recheck: Duration) -> (TxHandle, RigHandle, VirtualRigControl, Policy, Lease) {
    let (rig, control) = rig();
    let policy = Policy::default();
    let lease = Lease::default();
    let tx = spawn(rig.clone(), policy.clone(), lease.clone(), recheck);
    (tx, rig, control, policy, lease)
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key]
// Tests [@ANCHOR: radioctl_core_tx_actor_key_state]
// Tests [@ANCHOR: radioctl_core_tx_actor_key_request]
// Tests [@ANCHOR: radioctl_core_tx_actor_keyed]
// Tests [@ANCHOR: radioctl_core_tx_actor_arm]
// Tests [@ANCHOR: radioctl_core_tx_actor_run]
// Tests [@ANCHOR: radioctl_core_tx_actor_unkeying_result]
// Tests [@ANCHOR: radioctl_core_tx_actor_unkey]
// Tests [@ANCHOR: radioctl_core_tx_actor_state]
#[tokio::test(start_paused = true)]
async fn key_takes_the_lease_then_keys_and_unkey_releases_it_after_the_off() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    assert_eq!(tx.state(), KeyState::Idle);
    tx.key().await.expect("keyed");
    assert_eq!(tx.state(), KeyState::Keyed);
    assert!(control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1"]);

    // A second key while keyed is already satisfied and takes no second lease.
    tx.key().await.expect("still keyed");
    assert_eq!(lease.log(), ["acquire 1"]);

    tx.unkey().await.expect("off");
    settle().await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_policy]
#[tokio::test(start_paused = true)]
async fn a_policy_refusal_writes_nothing_and_takes_no_lease() {
    let (tx, _rig, control, policy, lease) = actor(Duration::from_secs(1));
    policy.refuse_key.store(true, Ordering::SeqCst);
    let err = tx.key().await.expect_err("refused");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert!(err.detail.contains("band closed"), "{}", err.detail);
    assert!(!control.state().ptt);
    assert_eq!(control.bytes_received(), 0, "nothing reached the rig");
    assert_eq!(policy.checks.load(Ordering::SeqCst), 1);
    assert!(
        !lease.log().iter().any(|l| l.starts_with("acquire")),
        "no lease was asked for"
    );
    assert_eq!(tx.state(), KeyState::Idle);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_lease_client]
#[tokio::test(start_paused = true)]
async fn a_denied_lease_refuses_the_key_on_and_is_given_back() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    lease.deny.store(true, Ordering::SeqCst);
    let err = tx.key().await.expect_err("denied");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert!(err.detail.contains("switch moving"), "{}", err.detail);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
    assert_eq!(tx.state(), KeyState::Idle);
}

#[tokio::test(start_paused = true)]
async fn an_unkey_while_arming_means_ptt_on_is_never_sent() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    lease.hold.store(true, Ordering::SeqCst);
    let key = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key().await })
    };
    settle().await;
    assert_eq!(tx.state(), KeyState::Arming);
    assert!(!control.state().ptt);

    tx.unkey().await.expect("off");
    // The held grant arrives late: nothing may key.
    lease.release_hold.notify_waiters();
    settle().await;
    let err = key.await.expect("task").expect_err("superseded");
    assert_eq!(err.kind, ErrorKind::Superseded);
    assert!(!control.state().ptt, "PTT-on was never sent");
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_spawn]
#[tokio::test(start_paused = true)]
async fn the_policy_is_rechecked_while_keyed_and_a_refusal_unkeys() {
    let (tx, _rig, control, policy, lease) = actor(Duration::from_secs(1));
    tx.key().await.expect("keyed");
    sleep(Duration::from_millis(2500)).await;
    assert_eq!(
        tx.state(),
        KeyState::Keyed,
        "a passing recheck leaves the key down"
    );

    policy.refuse_recheck.store(true, Ordering::SeqCst);
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_handle]
#[tokio::test(start_paused = true)]
async fn dropping_every_handle_while_keyed_unkeys() {
    let (tx, rig, control, _p, lease) = actor(Duration::from_secs(1));
    tx.key().await.expect("keyed");
    assert!(control.state().ptt);
    drop(tx);
    settle().await;
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
    drop(rig);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_no_lease]
// Tests [@ANCHOR: radioctl_core_tx_actor_watch]
#[tokio::test(start_paused = true)]
async fn an_unkey_in_idle_still_sends_the_off_and_no_lease_is_needed() {
    let (rig, control) = rig();
    let tx = spawn(
        rig.clone(),
        Policy::default(),
        NoLease,
        Duration::from_secs(1),
    );
    rig.set_ptt(true)
        .await
        .expect("keyed behind the actor's back");
    assert!(control.state().ptt);
    let mut watch = tx.watch();
    tx.unkey().await.expect("off");
    assert!(!control.state().ptt);
    assert_eq!(*watch.borrow_and_update(), KeyState::Idle);
    tx.key().await.expect("keys without a lease");
    assert!(control.state().ptt);
    tx.unkey().await.expect("off");
}

// Tests [@ANCHOR: radioctl_core_tx_actor_send_cw]
// Tests [@ANCHOR: radioctl_core_tx_actor_kind]
// Tests [@ANCHOR: radioctl_core_tx_actor_more_cw]
// Tests [@ANCHOR: radioctl_core_tx_actor_msg]
// Tests [@ANCHOR: radioctl_core_tx_actor_reply]
// Tests [@ANCHOR: radioctl_core_tx_actor_actor]
// Tests [@ANCHOR: radioctl_core_handle_cw_hold]
#[tokio::test(start_paused = true)]
async fn morse_takes_the_policy_and_the_lease_and_holds_it_until_the_text_is_over() {
    let (tx, rig, control, policy, lease) = actor(Duration::from_secs(1));
    tx.send_cw("cq").await.expect("buffered");
    assert_eq!(tx.state(), KeyState::Cw);
    assert_eq!(control.state().cw_sent, ["cq"]);
    assert!(!control.state().ptt, "the keyer sends it, no PTT-on");
    assert_eq!(policy.checks.load(Ordering::SeqCst), 1);
    assert_eq!(lease.log(), ["acquire 1"]);

    sleep(rig.cw_hold("cq") / 2).await;
    assert_eq!(tx.state(), KeyState::Cw, "still sending");
    assert_eq!(lease.log(), ["acquire 1"]);

    sleep(rig.cw_hold("cq")).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_policy_or_lease_refusal_sends_no_morse() {
    let (tx, _rig, control, policy, lease) = actor(Duration::from_secs(1));
    policy.refuse_key.store(true, Ordering::SeqCst);
    let err = tx.send_cw("cq").await.expect_err("refused");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert!(control.state().cw_sent.is_empty());
    assert!(!lease.log().iter().any(|l| l.starts_with("acquire")));
    policy.refuse_key.store(false, Ordering::SeqCst);
    lease.deny.store(true, Ordering::SeqCst);
    let err = tx.send_cw("cq").await.expect_err("denied");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert!(control.state().cw_sent.is_empty());
    assert_eq!(lease.log(), ["release 1", "acquire 2", "release 2"]);
    assert_eq!(tx.state(), KeyState::Idle);
}

#[tokio::test(start_paused = true)]
async fn an_unkey_stops_morse_in_progress_and_gives_the_lease_back() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    tx.send_cw("cq cq cq de k6bp k6bp").await.expect("buffered");
    assert_eq!(tx.state(), KeyState::Cw);
    tx.unkey().await.expect("off");
    settle().await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(
        control.state().cw_sent.is_empty(),
        "the keyer buffer was cleared"
    );
    assert!(control.state().cw_stops >= 1);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn an_unkey_while_morse_is_arming_means_no_text_is_sent() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    lease.hold.store(true, Ordering::SeqCst);
    let cw = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.send_cw("cq").await })
    };
    settle().await;
    assert_eq!(tx.state(), KeyState::Arming);
    tx.unkey().await.expect("off");
    lease.release_hold.notify_waiters();
    settle().await;
    let err = cw.await.expect("task").expect_err("superseded");
    assert_eq!(err.kind, ErrorKind::Superseded);
    assert!(
        control.state().cw_sent.is_empty(),
        "no text reached the keyer"
    );
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key_request]
#[tokio::test(start_paused = true)]
async fn an_unkey_while_morse_is_being_written_stops_the_text_the_rig_already_has() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    control.set_reply_delay(Duration::from_secs(1));
    let cw = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.send_cw("cq").await })
    };
    // The text has reached the rig; its answer has not come back, so the actor is still arming.
    sleep(Duration::from_millis(200)).await;
    assert_eq!(tx.state(), KeyState::Arming);
    // This slow a radio may not answer the read-back in time: the unkey may say so, and the actor goes on.
    let _ = tx.unkey().await;
    control.set_reply_delay(Duration::ZERO);
    sleep(Duration::from_secs(5)).await;
    let err = cw.await.expect("task").expect_err("superseded");
    assert_eq!(err.kind, ErrorKind::Superseded);
    assert!(
        control.state().cw_sent.is_empty(),
        "the text the rig had buffered was stopped"
    );
    assert!(control.state().cw_stops >= 1);
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn more_morse_extends_the_hold_and_a_key_waits_for_the_text_to_end() {
    let (tx, rig, control, _p, lease) = actor(Duration::from_secs(1));
    tx.send_cw("cq").await.expect("first");
    let one = rig.cw_hold("cq");
    sleep(one / 2).await;
    tx.send_cw("cq").await.expect("second");
    assert_eq!(lease.log(), ["acquire 1"], "one lease for both texts");
    // A key during Morse is served after the Morse, not over it.
    let key = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key().await })
    };
    sleep(one).await;
    assert_eq!(
        tx.state(),
        KeyState::Cw,
        "the first text's end did not end the hold"
    );
    assert!(!control.state().ptt);
    sleep(one * 2).await;
    key.await.expect("task").expect("keyed after the Morse");
    assert!(control.state().ptt);
    tx.unkey().await.expect("off");
}

fn timed(timing: Timing) -> (TxHandle, RigHandle, VirtualRigControl, Policy, Lease) {
    let (rig, control) = rig();
    let policy = Policy::default();
    let lease = Lease::default();
    let tx = spawn_with(rig.clone(), policy.clone(), lease.clone(), timing);
    (tx, rig, control, policy, lease)
}

fn beating() -> Timing {
    Timing {
        heartbeat: Some(Duration::from_secs(1)),
        ..Timing::new(Duration::from_secs(100))
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_timing]
// Tests [@ANCHOR: radioctl_core_tx_actor_spawn_with]
// Tests [@ANCHOR: radioctl_core_tx_actor_wait_for]
#[tokio::test(start_paused = true)]
async fn a_radio_that_answers_the_heartbeat_stays_keyed() {
    let (tx, _rig, control, _p, lease) = timed(beating());
    tx.key().await.expect("keyed");
    sleep(Duration::from_secs(20)).await;
    assert_eq!(tx.state(), KeyState::Keyed);
    assert!(control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_silent_radio_is_given_up_in_seconds_and_the_lease_stays_until_the_off_is_confirmed() {
    let (tx, _rig, control, _p, lease) = timed(beating());
    tx.key().await.expect("keyed");
    control.drop_replies(10_000);
    sleep(Duration::from_secs(20)).await;
    // Given up (three misses) and unkeying, but no answer has confirmed the off: the lease is still out.
    assert_eq!(tx.state(), KeyState::Unkeying);
    assert_eq!(
        lease.log(),
        ["acquire 1"],
        "the lease waits for a confirmed off"
    );
    control.drop_replies(0);
    sleep(Duration::from_secs(5)).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_radio_that_reports_it_is_not_keyed_ends_the_hold() {
    let (tx, rig, control, _p, lease) = timed(beating());
    tx.key().await.expect("keyed");
    // An off-only layer (the watchdog) unkeyed the radio behind the actor's back.
    rig.set_ptt(false).await.expect("off");
    sleep(Duration::from_secs(3)).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn the_lease_limit_unkeys_a_carrier_that_outlived_it() {
    let (tx, _rig, control, _p, lease) = timed(Timing {
        lease_max: Some(Duration::from_secs(5)),
        ..Timing::new(Duration::from_secs(100))
    });
    tx.key().await.expect("keyed");
    sleep(Duration::from_secs(4)).await;
    assert_eq!(tx.state(), KeyState::Keyed);
    sleep(Duration::from_secs(2)).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn at_the_lease_limit_a_failed_off_keeps_the_lease() {
    let (tx, _rig, control, _p, lease) = timed(Timing {
        lease_max: Some(Duration::from_secs(5)),
        ..Timing::new(Duration::from_secs(100))
    });
    tx.key().await.expect("keyed");
    control.drop_replies(10_000);
    sleep(Duration::from_secs(10)).await;
    assert_eq!(tx.state(), KeyState::Unkeying);
    assert_eq!(lease.log(), ["acquire 1"]);
    control.drop_replies(0);
    sleep(Duration::from_secs(5)).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_key_submitted_before_an_unkey_is_refused_even_when_it_is_served_after_it() {
    let (tx, _rig, control, _p, _lease) = actor(Duration::from_secs(1));
    tx.send_cw("cq cq cq").await.expect("morse");
    // This key waits behind the Morse; the unkey after it ends the Morse and must also cancel the key.
    let key = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key().await })
    };
    settle().await;
    tx.unkey().await.expect("off");
    settle().await;
    let err = key.await.expect("task").expect_err("superseded");
    assert_eq!(err.kind, ErrorKind::Superseded);
    assert!(!control.state().ptt);
    assert_eq!(tx.state(), KeyState::Idle);
}

/// A switch owner for the schedule test: tracks which nonces hold the path and whether any does now.
#[derive(Clone, Default)]
struct HeldLease {
    held: Arc<Mutex<Vec<u64>>>,
    acquired: Arc<Mutex<Vec<u64>>>,
    released: Arc<Mutex<Vec<u64>>>,
    delay_ms: Arc<AtomicU64>,
}

impl LeaseClient for HeldLease {
    async fn acquire(&self, nonce: u64) -> Result<(), String> {
        let d = self.delay_ms.load(Ordering::SeqCst);
        if d > 0 {
            sleep(Duration::from_millis(d)).await;
        }
        self.acquired.lock().expect("lock").push(nonce);
        self.held.lock().expect("lock").push(nonce);
        Ok(())
    }
    async fn release(&self, nonce: u64) {
        self.held.lock().expect("lock").retain(|n| *n != nonce);
        self.released.lock().expect("lock").push(nonce);
    }
}

/// A small seeded generator (the test needs repeatable choices, not quality).
struct Seed(u64);

impl Seed {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_run]
// Tests [@ANCHOR: radioctl_core_tx_actor_arm]
#[tokio::test(start_paused = true)]
async fn random_schedules_keep_i1_i3_and_leave_nothing_wedged() {
    for seed in 1..=300u64 {
        let mut rng = Seed(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (rig, control) = rig();
        let policy = Policy::default();
        let lease = HeldLease::default();
        let tx = spawn_with(
            rig.clone(),
            policy.clone(),
            lease.clone(),
            Timing {
                heartbeat: Some(Duration::from_millis(700)),
                lease_max: Some(Duration::from_secs(8)),
                ..Timing::new(Duration::from_secs(1))
            },
        );
        let mut tasks = Vec::new();
        // Submission order: true = a key or Morse request, false = an off request.
        let mut order: Vec<bool> = Vec::new();
        for _ in 0..30 {
            match rng.next(8) {
                0 | 1 => {
                    order.push(true);
                    let tx = tx.clone();
                    tasks.push(tokio::spawn(async move { tx.key().await }));
                }
                2 => {
                    order.push(true);
                    let tx = tx.clone();
                    tasks.push(tokio::spawn(async move { tx.send_cw("cq").await }));
                }
                3 | 4 => {
                    order.push(false);
                    tx.unkey().await.ok();
                }
                5 => {
                    // An off-only layer (the watchdog): straight to the rig.
                    order.push(false);
                    rig.set_ptt(false).await.ok();
                }
                6 => policy.refuse_key.store(rng.next(2) == 0, Ordering::SeqCst),
                _ => lease.delay_ms.store(rng.next(1500), Ordering::SeqCst),
            }
            sleep(Duration::from_millis(rng.next(1200))).await;
            // I3 for the lease: a carrier is never up without the antenna path held.
            if control.state().ptt {
                assert!(
                    !lease.held.lock().expect("lock").is_empty(),
                    "seed {seed}: PTT on with no lease held"
                );
            }
        }
        // Let everything in flight finish, then look at I1: after the last off request nothing submitted
        // before it may be keyed.
        policy.refuse_key.store(false, Ordering::SeqCst);
        lease.delay_ms.store(0, Ordering::SeqCst);
        sleep(Duration::from_secs(12)).await;
        let key_after_last_off = order
            .iter()
            .rposition(|k| !*k)
            .map_or(order.contains(&true), |i| order[i + 1..].contains(&true));
        if !key_after_last_off {
            assert!(
                !control.state().ptt,
                "seed {seed}: keyed after the last off request"
            );
        }
        // No wedge: ending it all leaves every actor Idle, no carrier and no lease out.
        tx.unkey().await.ok();
        sleep(Duration::from_secs(5)).await;
        assert_eq!(tx.state(), KeyState::Idle, "seed {seed}");
        assert!(!control.state().ptt, "seed {seed}");
        assert!(
            lease.held.lock().expect("lock").is_empty(),
            "seed {seed}: a lease is still out"
        );
        let released = lease.released.lock().expect("lock").clone();
        for n in lease.acquired.lock().expect("lock").iter() {
            assert!(
                released.contains(n),
                "seed {seed}: lease {n} was never given back"
            );
        }
        for t in tasks {
            let _ = t.await;
        }
    }
}

/// The model's I1 counterexamples (hams_open `models/tx_protocol/traces/tx_actor.json`, written by that crate's
/// `tests/actor_traces.rs`): `(name, events)`.
fn model_traces() -> Vec<(String, Vec<String>)> {
    const FILE: &str = include_str!("../../../../models/tx_protocol/traces/tx_actor.json");
    FILE.split("\"name\": \"")
        .skip(1)
        .map(|chunk| {
            let name = chunk[..chunk.find('"').expect("name end")].to_string();
            let from = chunk.find("\"events\": [").expect("events") + "\"events\": [".len();
            let list = &chunk[from..from + chunk[from..].find(']').expect("events end")];
            let events = list
                .trim()
                .trim_matches('"')
                .split("\", \"")
                .map(str::to_string)
                .collect();
            (name, events)
        })
        .collect()
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key]
// Tests [@ANCHOR: radioctl_core_tx_actor_unkey]
#[tokio::test(start_paused = true)]
async fn the_models_i1_counterexamples_end_unkeyed_on_the_real_actor() {
    let traces = model_traces();
    assert!(traces.len() >= 3, "the model's traces were not read");
    for (name, events) in traces {
        let (tx, rig, control, _p, lease) = actor(Duration::from_secs(1));
        let mut last_key = None;
        let mut last_off = None;
        let mut keys = Vec::new();
        for (i, e) in events.iter().enumerate() {
            let kind = e.split('(').next().expect("event");
            match kind {
                // A key request whose antenna lease is not granted until the trace's GrantIn.
                "UserKey" => {
                    lease.hold.store(true, Ordering::SeqCst);
                    let tx = tx.clone();
                    keys.push(tokio::spawn(async move { tx.key().await }));
                    last_key = Some(i);
                    settle().await;
                }
                // An off-only layer (the watchdog, the kill switch): straight to the rig, not through the actor.
                "LocalKill" | "RelayKill" => {
                    rig.set_ptt(false).await.expect("off");
                    last_off = Some(i);
                }
                "UserUnkey" => {
                    tx.unkey().await.expect("off");
                    last_off = Some(i);
                }
                "GrantIn" => {
                    lease.hold.store(false, Ordering::SeqCst);
                    lease.release_hold.notify_waiters();
                    settle().await;
                }
                // Message delivery, mailbox and port-section steps happen on their own in the real actor.
                _ => {}
            }
        }
        lease.hold.store(false, Ordering::SeqCst);
        lease.release_hold.notify_waiters();
        sleep(Duration::from_secs(3)).await;
        let (key, off) = (last_key.expect("a key"), last_off.expect("an off"));
        assert!(
            off > key,
            "{name}: the trace ends with an off request after the key"
        );
        assert!(
            !control.state().ptt,
            "{name}: PTT is on after an off request that came after the key request ({events:?})"
        );
        tx.unkey().await.ok();
        for k in keys {
            let _ = k.await;
        }
    }
}

/// A policy with an owner type that logs every call, to show the owner reaches the checks and the hooks.
#[derive(Clone, Default)]
struct OwnerPolicy {
    log: Arc<Mutex<Vec<String>>>,
}

impl OwnerPolicy {
    fn log(&self) -> Vec<String> {
        self.log.lock().expect("log").clone()
    }
    fn note(&self, what: &str, owner: u8) {
        self.log
            .lock()
            .expect("log")
            .push(format!("{what} {owner}"));
    }
}

impl TxPolicy for OwnerPolicy {
    type Owner = u8;
    async fn check(&self, _rig: &RigHandle, owner: u8) -> Result<(), String> {
        self.note("check", owner);
        if owner == 9 {
            return Err("not yours".into());
        }
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, owner: u8) -> Result<(), String> {
        self.note("recheck", owner);
        Ok(())
    }
    async fn keyed(&self, owner: u8) {
        self.note("keyed", owner);
    }
    async fn ended(&self, owner: u8) {
        self.note("ended", owner);
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key_as]
// Tests [@ANCHOR: radioctl_core_tx_actor_policy]
#[tokio::test(start_paused = true)]
async fn the_owner_reaches_the_checks_and_the_hooks_run_around_the_carrier() {
    let (rig, control) = rig();
    let policy = OwnerPolicy::default();
    let tx = spawn(rig, policy.clone(), NoLease, Duration::from_secs(1));
    tx.key_as(7).await.expect("keyed");
    // keyed ran before the key was answered, so the carrier is already bookkept.
    assert_eq!(policy.log(), ["check 7", "keyed 7"]);
    assert!(control.state().ptt);
    sleep(Duration::from_millis(2500)).await;
    assert_eq!(
        policy.log(),
        ["check 7", "keyed 7", "recheck 7", "recheck 7"]
    );
    tx.unkey().await.expect("off");
    settle().await;
    assert_eq!(policy.log().last().map(String::as_str), Some("ended 7"));
    assert!(!control.state().ptt);
}

#[tokio::test(start_paused = true)]
async fn a_refused_owner_writes_nothing_and_runs_no_hook() {
    let (rig, control) = rig();
    let policy = OwnerPolicy::default();
    let tx = spawn(rig, policy.clone(), NoLease, Duration::from_secs(1));
    let err = tx.key_as(9).await.expect_err("refused");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert_eq!(policy.log(), ["check 9"]);
    assert!(!control.state().ptt);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_send_cw_as]
#[tokio::test(start_paused = true)]
async fn morse_carries_its_owner_to_the_check_and_runs_no_carrier_hook() {
    let (rig, _control) = rig();
    let policy = OwnerPolicy::default();
    let tx = spawn(rig, policy.clone(), NoLease, Duration::from_secs(1));
    tx.send_cw_as(4, "CQ").await.expect("cw");
    sleep(Duration::from_secs(30)).await;
    assert_eq!(policy.log().first().map(String::as_str), Some("check 4"));
    assert!(!policy
        .log()
        .iter()
        .any(|l| l.starts_with("keyed") || l.starts_with("ended")));
}

#[tokio::test(start_paused = true)]
async fn an_unkey_while_arming_still_runs_ended_for_the_owner() {
    let (rig, control) = rig();
    let policy = OwnerPolicy::default();
    let lease = Lease::default();
    lease.hold.store(true, Ordering::SeqCst);
    let tx = spawn(rig, policy.clone(), lease.clone(), Duration::from_secs(1));
    let key = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key_as(5).await })
    };
    settle().await;
    tx.unkey().await.expect("off");
    let err = key.await.expect("task").expect_err("superseded");
    assert_eq!(err.kind, ErrorKind::Superseded);
    assert_eq!(policy.log(), ["check 5", "ended 5"]);
    assert!(!control.state().ptt);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_keyed]
#[tokio::test(start_paused = true)]
async fn a_key_for_a_refused_owner_is_not_answered_ok_by_another_owners_hold() {
    let (rig, control) = rig();
    let policy = OwnerPolicy::default();
    let tx = spawn(rig, policy.clone(), NoLease, Duration::from_secs(1));
    tx.key_as(7).await.expect("keyed");
    let err = tx
        .key_as(9)
        .await
        .expect_err("owner 9 is refused by the policy");
    assert_eq!(err.kind, ErrorKind::Rejected);
    // the hold of owner 7 goes on
    assert!(control.state().ptt);
    tx.key_as(7).await.expect("the holder may ask again");
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key_request]
#[tokio::test(start_paused = true)]
async fn a_key_for_a_refused_owner_is_not_answered_ok_by_another_owners_arming() {
    let (rig, control) = rig();
    let policy = OwnerPolicy::default();
    let lease = Lease::default();
    lease.hold.store(true, Ordering::SeqCst);
    let tx = spawn(rig, policy.clone(), lease.clone(), Duration::from_secs(1));
    let first = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key_as(7).await })
    };
    settle().await;
    let joiner = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key_as(9).await })
    };
    settle().await;
    lease.release_hold.notify_one();
    first.await.expect("task").expect("owner 7 keyed");
    let err = joiner
        .await
        .expect("task")
        .expect_err("owner 9 is refused by the policy");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert!(policy.log().contains(&"check 9".to_string()));
    // the hold of owner 7 goes on
    assert!(control.state().ptt);
}

/// A policy that logs its hooks with the rig's PTT as it was at each.
#[derive(Clone)]
struct HookPolicy {
    control: Arc<VirtualRigControl>,
    log: Arc<Mutex<Vec<(&'static str, bool)>>>,
    refuse_keying: Arc<AtomicBool>,
}

impl HookPolicy {
    fn note(&self, what: &'static str) {
        let ptt = self.control.state().ptt;
        self.log.lock().expect("log").push((what, ptt));
    }
}

impl TxPolicy for HookPolicy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn keying(&self, _owner: ()) -> Result<(), String> {
        self.note("keying");
        if self.refuse_keying.load(Ordering::SeqCst) {
            Err("no watchdog".into())
        } else {
            Ok(())
        }
    }
    async fn ended(&self, _owner: ()) {
        self.note("ended");
    }
}

fn hooked() -> (TxHandle, Arc<VirtualRigControl>, HookPolicy, Lease) {
    let (rig, control) = rig();
    let control = Arc::new(control);
    let policy = HookPolicy {
        control: control.clone(),
        log: Arc::default(),
        refuse_keying: Arc::default(),
    };
    let lease = Lease::default();
    let tx = spawn(rig, policy.clone(), lease.clone(), Duration::from_secs(1));
    (tx, control, policy, lease)
}

// Tests [@ANCHOR: radioctl_core_tx_actor_policy]
#[tokio::test(start_paused = true)]
async fn the_keying_hook_runs_before_ptt_on_and_its_refusal_keeps_the_rig_unkeyed() {
    let (tx, control, policy, lease) = hooked();
    tx.key().await.expect("keyed");
    assert_eq!(*policy.log.lock().expect("log"), [("keying", false)]);
    tx.unkey().await.expect("off");
    settle().await;

    policy.log.lock().expect("log").clear();
    policy.refuse_keying.store(true, Ordering::SeqCst);
    let err = tx.key().await.expect_err("refused");
    assert_eq!(err.kind, ErrorKind::Rejected);
    settle().await;
    assert!(!control.state().ptt);
    assert_eq!(
        *policy.log.lock().expect("log"),
        [("keying", false), ("ended", false)]
    );
    assert_eq!(lease.log().last().map(String::as_str), Some("release 2"));
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key_request]
#[tokio::test(start_paused = true)]
async fn a_ptt_on_whose_reply_is_lost_leaves_the_rig_unkeyed_and_tells_the_policy() {
    let (tx, control, policy, lease) = hooked();
    control.drop_replies(1);
    let err = tx.key().await.expect_err("the reply was lost");
    assert_ne!(err.kind, ErrorKind::Superseded);
    sleep(Duration::from_secs(10)).await;
    assert!(!control.state().ptt, "the rig is left unkeyed");
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(
        policy.log.lock().expect("log").last(),
        Some(&("ended", false))
    );
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_retune]
// Tests [@ANCHOR: radioctl_core_tx_actor_retune_permit]
// Tests [@ANCHOR: radioctl_core_tx_actor_retune_permit_drop]
// Tests [@ANCHOR: radioctl_core_tx_actor_answer_retune]
#[tokio::test(start_paused = true)]
async fn a_retune_permit_holds_off_key_ons_and_morse_until_it_is_dropped() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    let permit = tx.retune(false).await.expect("idle radio");
    assert_eq!(tx.key().await.expect_err("held").kind, ErrorKind::Rejected);
    assert!(tx.send_cw("CQ").await.is_err());
    assert!(tx.retune(false).await.is_err(), "one retune at a time");
    assert!(!control.state().ptt);
    assert_eq!(control.bytes_received(), 0, "nothing reached the rig");
    assert!(lease.log().is_empty());
    tx.unkey().await.expect("an unkey is never held up");
    drop(permit);
    tx.key().await.expect("keys after the retune");
    tx.unkey().await.expect("off");
}

// Tests [@ANCHOR: radioctl_core_tx_actor_retune]
#[tokio::test(start_paused = true)]
async fn a_retune_on_the_air_is_the_callers_choice_and_pauses_the_recheck() {
    let (tx, _rig, control, policy, _l) = actor(Duration::from_secs(1));
    tx.key().await.expect("keyed");
    assert!(tx.retune(false).await.is_err());
    let permit = tx.retune(true).await.expect("on the air");
    policy.refuse_recheck.store(true, Ordering::SeqCst);
    sleep(Duration::from_secs(3)).await;
    assert!(control.state().ptt, "not judged during the retune");
    assert!(tx.key().await.is_err(), "no re-key during a retune");
    drop(permit);
    sleep(Duration::from_millis(1500)).await;
    assert!(!control.state().ptt, "judged once the retune is over");
}

// Tests [@ANCHOR: radioctl_core_tx_actor_retune]
#[tokio::test(start_paused = true)]
async fn a_retune_is_refused_while_arming_and_while_morse_is_sent() {
    let (tx, _rig, _control, _p, lease) = actor(Duration::from_secs(1));
    lease.hold.store(true, Ordering::SeqCst);
    let key = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.key().await })
    };
    settle().await;
    assert!(tx.retune(true).await.is_err(), "arming");
    tx.unkey().await.expect("off");
    let _ = key.await.expect("task");
    lease.hold.store(false, Ordering::SeqCst);
    tx.send_cw("CQ CQ CQ").await.expect("morse");
    assert!(tx.retune(true).await.is_err(), "morse");
    tx.unkey().await.expect("off");
}

/// Refuses pieces from the `allow`th on, and counts the Morse hooks.
#[derive(Clone)]
struct PiecePolicy {
    allow: Arc<AtomicU64>,
    asked: Arc<AtomicU64>,
    started: Arc<AtomicU64>,
    ended: Arc<AtomicU64>,
}

impl TxPolicy for PiecePolicy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn check_chunk(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        if self.asked.fetch_add(1, Ordering::SeqCst) < self.allow.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err("duty".into())
        }
    }
    async fn cw_started(&self, _owner: ()) {
        self.started.fetch_add(1, Ordering::SeqCst);
    }
    async fn cw_ended(&self, _owner: ()) {
        self.ended.fetch_add(1, Ordering::SeqCst);
    }
}

fn pieces() -> Vec<String> {
    vec!["E".into(), "E".into(), "E".into()]
}

fn morse() -> (TxHandle, RigHandle, VirtualRigControl, PiecePolicy, Lease) {
    let (rig, control) = rig();
    let policy = PiecePolicy {
        allow: Arc::new(AtomicU64::new(u64::MAX)),
        asked: Arc::default(),
        started: Arc::default(),
        ended: Arc::default(),
    };
    let lease = Lease::default();
    let tx = spawn(
        rig.clone(),
        policy.clone(),
        lease.clone(),
        Duration::from_secs(1),
    );
    (tx, rig, control, policy, lease)
}

fn queued(tx: &TxHandle) -> tokio::task::JoinHandle<Result<(), ErrorKind>> {
    let tx = tx.clone();
    tokio::spawn(async move { tx.send_cw_queued((), pieces()).await.map_err(|e| e.kind) })
}

fn count(n: &AtomicU64) -> u64 {
    n.load(Ordering::SeqCst)
}

// Tests [@ANCHOR: radioctl_core_tx_actor_send_cw_queued]
// Tests [@ANCHOR: radioctl_core_tx_actor_job]
// Tests [@ANCHOR: radioctl_core_tx_actor_next_job]
// Tests [@ANCHOR: radioctl_core_tx_actor_start_job]
// Tests [@ANCHOR: radioctl_core_tx_actor_piece]
// Tests [@ANCHOR: radioctl_core_tx_actor_finish_job]
#[tokio::test(start_paused = true)]
async fn queued_messages_are_checked_piece_by_piece_and_take_turns() {
    let (tx, _rig, _control, policy, lease) = morse();
    let first = queued(&tx);
    let second = queued(&tx);
    assert_eq!(first.await.expect("task"), Ok(()));
    assert_eq!(count(&policy.ended), 1);
    assert_eq!(second.await.expect("task"), Ok(()));
    assert_eq!(count(&policy.asked), 6);
    assert_eq!((count(&policy.started), count(&policy.ended)), (2, 2));
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(
        lease.log(),
        ["acquire 1", "release 1", "acquire 2", "release 2"]
    );
}

// Tests [@ANCHOR: radioctl_core_tx_actor_piece]
#[tokio::test(start_paused = true)]
async fn a_refused_piece_ends_the_message_and_writes_no_more() {
    let (tx, _rig, control, policy, _l) = morse();
    policy.allow.store(1, Ordering::SeqCst);
    let message = queued(&tx);
    assert_eq!(message.await.expect("task"), Err(ErrorKind::Rejected));
    assert_eq!(count(&policy.ended), 1);
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(
        count(&policy.asked),
        2,
        "nothing was asked, or sent, after the refusal"
    );
    assert!(!control.state().ptt);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_stop_cw]
// Tests [@ANCHOR: radioctl_core_tx_actor_end_queued]
#[tokio::test(start_paused = true)]
async fn an_unkey_or_a_stop_ends_the_message_being_sent_and_those_waiting() {
    for unkey in [true, false] {
        let (tx, _rig, _control, policy, _l) = morse();
        let first = queued(&tx);
        let second = queued(&tx);
        settle().await;
        assert_eq!(tx.state(), KeyState::Cw);
        if unkey {
            tx.unkey().await.expect("off");
        } else {
            tx.stop_cw().await.expect("stopped");
        }
        assert_eq!(first.await.expect("task"), Err(ErrorKind::Superseded));
        assert_eq!(second.await.expect("task"), Err(ErrorKind::Superseded));
        settle().await;
        assert_eq!(count(&policy.asked), 1, "no further piece");
        assert_eq!(tx.state(), KeyState::Idle);
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_ride]
#[tokio::test(start_paused = true)]
async fn a_message_rides_a_carrier_without_ending_it() {
    let (tx, _rig, control, policy, lease) = morse();
    tx.key().await.expect("keyed");
    queued(&tx).await.expect("task").expect("sent");
    assert!(control.state().ptt, "the carrier stays up");
    assert_eq!(tx.state(), KeyState::Keyed);
    assert_eq!(count(&policy.ended), 1);
    assert_eq!(lease.log(), ["acquire 1"]);
    let message = queued(&tx);
    settle().await;
    tx.stop_cw().await.expect("stopped");
    assert_eq!(message.await.expect("task"), Err(ErrorKind::Superseded));
    assert!(control.state().ptt, "a stop leaves the carrier");
    tx.unkey().await.expect("off");
}

// Tests [@ANCHOR: radioctl_core_tx_actor_next_job]
#[tokio::test(start_paused = true)]
async fn a_message_waits_for_a_retune_and_one_given_up_is_not_sent() {
    let (tx, _rig, control, policy, _l) = morse();
    let permit = tx.retune(false).await.expect("idle");
    let given_up = tokio::time::timeout(Duration::from_secs(1), tx.send_cw_queued((), pieces()));
    assert!(given_up.await.is_err());
    let message = queued(&tx);
    settle().await;
    assert_eq!(control.bytes_received(), 0);
    drop(permit);
    assert_eq!(message.await.expect("task"), Ok(()));
    assert_eq!(count(&policy.started), 1);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key_hold_as]
// Tests [@ANCHOR: radioctl_core_tx_actor_hold]
// Tests [@ANCHOR: radioctl_core_tx_actor_unkey_hold]
// Tests [@ANCHOR: radioctl_core_tx_actor_new_hold]
#[tokio::test(start_paused = true)]
async fn an_unkey_naming_a_hold_cuts_only_that_hold() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(1));
    assert_eq!(tx.hold(), None);
    let first = tx.key_hold_as(()).await.expect("keyed");
    assert_eq!(tx.hold(), Some(first));
    tx.unkey().await.expect("off");
    assert_eq!(tx.hold(), None);
    let second = tx.key_hold_as(()).await.expect("keyed again");
    assert_ne!(first, second);
    let written = control.bytes_received();
    assert_eq!(tx.unkey_hold(first).await, Ok(false));
    assert!(control.state().ptt, "a newer hold stays up");
    assert_eq!(control.bytes_received(), written, "nothing was written");
    assert_eq!(tx.unkey_hold(second).await, Ok(true));
    assert!(!control.state().ptt);
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(tx.unkey_hold(second).await, Ok(false));
    assert_eq!(
        lease.log(),
        ["acquire 1", "release 1", "acquire 2", "release 2"]
    );
}

/// Logs who each check, recheck and hook was for.
#[derive(Clone, Default)]
struct RekeyPolicy {
    log: Arc<Mutex<Vec<(&'static str, u32)>>>,
}

impl RekeyPolicy {
    fn note(&self, what: &'static str, owner: u32) {
        self.log.lock().expect("log").push((what, owner));
    }
}

impl TxPolicy for RekeyPolicy {
    type Owner = u32;
    async fn check(&self, _rig: &RigHandle, owner: u32) -> Result<(), String> {
        if owner == 9 {
            Err("not yours".into())
        } else {
            Ok(())
        }
    }
    async fn recheck(&self, _rig: &RigHandle, owner: u32) -> Result<(), String> {
        self.note("recheck", owner);
        Ok(())
    }
    async fn keyed(&self, owner: u32) {
        self.note("keyed", owner);
    }
    async fn rekeyed(&self, owner: u32) {
        self.note("rekeyed", owner);
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_rekey]
// Tests [@ANCHOR: radioctl_core_tx_actor_policy]
#[tokio::test(start_paused = true)]
async fn a_re_key_writes_ptt_again_and_moves_the_hold_to_its_owner() {
    let (rig, control) = rig();
    let policy = RekeyPolicy::default();
    let tx = spawn(rig, policy.clone(), NoLease, Duration::from_secs(1));
    let first = tx.key_hold_as(1).await.expect("keyed");
    // The rig was unkeyed by hand: asking again keys it again.
    control.front_panel(PanelChange::Ptt(false));
    let second = tx.key_hold_as(2).await.expect("re-keyed");
    assert!(control.state().ptt);
    assert_ne!(first, second);
    assert_eq!(
        tx.unkey_hold(first).await,
        Ok(false),
        "the old hold is gone"
    );
    assert!(tx.key_as(9).await.is_err());
    sleep(Duration::from_millis(1500)).await;
    assert!(control.state().ptt, "a refused re-key leaves the carrier");
    assert_eq!(tx.hold(), Some(second));
    assert_eq!(
        *policy.log.lock().expect("log"),
        [("keyed", 1), ("rekeyed", 2), ("recheck", 2)]
    );
    tx.unkey().await.expect("off");
}

/// A rig whose own transmit watchdog allows `max_transmit`.
fn watched_rig(max_transmit: Duration) -> (RigHandle, VirtualRigControl) {
    let desc = RigDescription::ic7300();
    let v = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), v, Duration::ZERO);
    let options = RigOptions {
        poll: PollConfig {
            enabled: false,
            ..PollConfig::default()
        },
        max_transmit,
        ..RigOptions::default()
    };
    let handle =
        spawn_current(CivEngine::new(desc).expect("engine"), stream, options).expect("spawn");
    handle.open_transmit_gate(TransmitPermit::new("tx actor test"));
    (handle, control)
}

// Tests [@ANCHOR: radioctl_core_tx_actor_release_after_morse]
#[tokio::test(start_paused = true)]
async fn back_to_back_morse_does_not_run_into_the_rigs_transmit_watchdog() {
    let (probe, _control) = rig();
    let one = probe.cw_hold("E");
    let (rig, _control) = watched_rig(one * 3);
    let tx = spawn(rig.clone(), Policy::default(), NoLease, one * 100);
    let started = tokio::time::Instant::now();
    for _ in 0..8 {
        tx.send_cw_queued((), vec!["E".into()]).await.expect("sent");
    }
    assert!(
        started.elapsed() > one * 6,
        "well past the watchdog's limit"
    );
    assert_eq!(rig.stats().watchdog_unkeys, 0);
}

// Tests [@ANCHOR: radioctl_core_tx_actor_release_after_morse]
#[tokio::test(start_paused = true)]
async fn the_watchdog_still_unkeys_a_transmitter_stuck_on_after_morse() {
    let (probe, _control) = rig();
    let one = probe.cw_hold("E");
    let (rig, control) = watched_rig(one * 3);
    let tx = spawn(rig.clone(), Policy::default(), NoLease, one * 100);
    let message = {
        let tx = tx.clone();
        tokio::spawn(async move { tx.send_cw_queued((), vec!["E".into()]).await })
    };
    settle().await;
    // The radio sticks in transmit during the message.
    control.front_panel(PanelChange::Ptt(true));
    message.await.expect("task").expect("sent");
    assert!(control.state().ptt, "still transmitting after the message");
    sleep(one * 4).await;
    assert!(!control.state().ptt, "the watchdog unkeyed it");
    assert_eq!(rig.stats().watchdog_unkeys, 1);
}

#[derive(Clone, Default)]
struct OffPolicy(Arc<Mutex<Vec<&'static str>>>);

impl TxPolicy for OffPolicy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn off_failed(&self, _owner: (), _reason: &str) {
        self.0.lock().expect("log").push("off_failed");
    }
    async fn ended(&self, _owner: ()) {
        self.0.lock().expect("log").push("ended");
    }
}

fn off_watched() -> (TxHandle, Arc<VirtualRigControl>, OffPolicy, Lease) {
    let (rig, control) = rig();
    let (policy, lease) = (OffPolicy::default(), Lease::default());
    let tx = spawn(rig, policy.clone(), lease.clone(), Duration::from_secs(1));
    (tx, Arc::new(control), policy, lease)
}

// Tests [@ANCHOR: radioctl_core_tx_actor_try_off]
// Tests [@ANCHOR: radioctl_core_tx_actor_begin_off]
// Tests [@ANCHOR: radioctl_core_tx_actor_off_done]
// Tests [@ANCHOR: radioctl_core_tx_actor_join_off]
// Tests [@ANCHOR: radioctl_core_tx_actor_off_waiter]
// Tests [@ANCHOR: radioctl_core_tx_actor_off_waiter_answer]
// Tests [@ANCHOR: radioctl_core_tx_actor_off_attempt]
// Tests [@ANCHOR: radioctl_core_tx_actor_owed]
// Tests [@ANCHOR: radioctl_core_tx_actor_owed_turn]
// Tests [@ANCHOR: radioctl_virtual_rig_set_ptt_faults]
// Tests [@ANCHOR: radioctl_virtual_io_set_ptt_faults]
#[tokio::test(start_paused = true)]
async fn an_off_the_radio_does_not_obey_is_reported_keeps_the_lease_and_leaves_the_actor_answering()
{
    let (tx, control, policy, lease) = off_watched();
    tx.key().await.expect("keyed");
    let hold = tx.hold().expect("hold");
    control.set_ptt_faults(true, false);
    let err = tx.unkey().await.expect_err("still keyed");
    assert!(
        err.detail.contains("still reports PTT on"),
        "{}",
        err.detail
    );
    assert_eq!(tx.state(), KeyState::Unkeying);
    // Served at once while the off is outstanding.
    let refused = tx
        .key()
        .await
        .expect_err("no key-on over an unconfirmed off");
    assert_eq!(refused.kind, ErrorKind::Rejected);
    assert!(tx.send_cw("e").await.is_err());
    assert!(tx.retune(true).await.is_err());
    assert!(
        tx.unkey_hold(hold).await.is_err(),
        "the same hold is retried"
    );
    sleep(Duration::from_secs(5)).await;
    assert_eq!(lease.log(), ["acquire 1"]);
    assert_eq!(*policy.0.lock().expect("log"), ["off_failed"]);
    control.set_ptt_faults(false, false);
    sleep(Duration::from_secs(2)).await;
    assert_eq!(tx.state(), KeyState::Idle);
    assert!(!control.state().ptt);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
    assert_eq!(*policy.0.lock().expect("log"), ["off_failed", "ended"]);
}

#[tokio::test(start_paused = true)]
async fn an_off_never_confirmed_keeps_the_lease_after_every_handle_is_gone() {
    let (tx, control, _policy, lease) = off_watched();
    tx.key().await.expect("keyed");
    control.set_ptt_faults(true, false);
    control.drop_replies(10_000);
    assert!(tx.unkey().await.is_err());
    drop(tx);
    sleep(Duration::from_secs(30)).await;
    assert_eq!(
        lease.log(),
        ["acquire 1"],
        "nothing showed the radio unkeyed"
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_ptt_on_is_followed_by_a_confirmed_off_before_the_lease_goes_back() {
    let (tx, control, policy, lease) = off_watched();
    control.set_ptt_faults(false, true);
    let err = tx.key().await.expect_err("refused by the rig");
    assert_eq!(err.kind, ErrorKind::Rejected);
    settle().await;
    assert!(!control.state().ptt, "the off followed the refusal");
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(*policy.0.lock().expect("log"), ["ended"]);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

/// Panics in the named hook, once.
#[derive(Clone, Default)]
struct PanicPolicy(Arc<Mutex<Option<&'static str>>>);

impl PanicPolicy {
    fn hit(&self, hook: &str) {
        let armed = self.0.lock().expect("armed").take_if(|h| *h == hook);
        assert!(armed.is_none(), "policy hook {hook} panics on purpose");
    }
}

impl TxPolicy for PanicPolicy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        self.hit("check");
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        self.hit("recheck");
        Ok(())
    }
    async fn keying(&self, _owner: ()) -> Result<(), String> {
        self.hit("keying");
        Ok(())
    }
    async fn keyed(&self, _owner: ()) {
        self.hit("keyed");
    }
    async fn ended(&self, _owner: ()) {
        self.hit("ended");
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_caught]
#[tokio::test(start_paused = true)]
async fn a_panic_in_any_hook_leaves_the_rig_unkeyed_and_the_actor_serving() {
    for hook in ["check", "keying", "keyed", "recheck", "ended"] {
        let (rig, control) = rig();
        let (policy, lease) = (PanicPolicy::default(), Lease::default());
        let tx = spawn(rig, policy.clone(), lease.clone(), Duration::from_secs(1));
        *policy.0.lock().expect("armed") = Some(hook);
        let first = tx.key().await;
        match hook {
            "check" | "keying" | "keyed" => assert!(first.is_err(), "{hook}"),
            "recheck" => sleep(Duration::from_secs(3)).await,
            _ => tx.unkey().await.expect("off"),
        }
        settle().await;
        assert!(!control.state().ptt, "{hook}");
        assert_eq!(tx.state(), KeyState::Idle, "{hook}");
        let log = lease.log();
        if hook == "check" {
            assert_eq!(log, ["release 1"], "{hook}");
        } else {
            assert_eq!(log, ["acquire 1", "release 1"], "{hook}");
        }
        tx.key().await.expect("the actor is still there");
        tx.unkey().await.expect("off");
    }
}

struct Busy;

impl TxPolicy for Busy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    fn refuses_when_busy(&self) -> bool {
        true
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_key_hold_at]
// Tests [@ANCHOR: radioctl_core_tx_actor_send_cw_queued_at]
#[tokio::test(start_paused = true)]
async fn a_request_stamped_before_an_unkey_is_refused() {
    let (tx, rig, control, _p, _lease) = actor(Duration::from_secs(1));
    let stamp = rig.off_epoch();
    tx.unkey().await.expect("off");
    let key = tx.key_hold_at(stamp, ()).await.expect_err("stale key");
    assert_eq!(key.kind, ErrorKind::Superseded);
    let cw = tx.send_cw_queued_at(stamp, (), vec!["e".into()]).await;
    assert_eq!(cw.expect_err("stale Morse").kind, ErrorKind::Superseded);
    assert!(!control.state().ptt);
    assert!(control.state().cw_sent.is_empty());
}

// Tests [@ANCHOR: radioctl_core_tx_actor_unkey_nowait]
#[tokio::test(start_paused = true)]
async fn an_unkey_notice_ends_the_hold() {
    let (tx, _rig, control, _p, lease) = actor(Duration::from_secs(100));
    tx.key().await.expect("keyed");
    tx.unkey_nowait();
    settle().await;
    assert!(!control.state().ptt);
    assert_eq!(tx.state(), KeyState::Idle);
    assert_eq!(lease.log(), ["acquire 1", "release 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_policy_may_refuse_a_key_while_morse_is_sent() {
    let (rig, control) = rig();
    let tx = spawn(rig, Busy, NoLease, Duration::from_secs(1));
    tx.send_cw("cq cq cq").await.expect("morse");
    let err = tx.key().await.expect_err("busy");
    assert_eq!(err.kind, ErrorKind::Rejected);
    assert!(!control.state().ptt);
}

/// A policy that knows how long its Morse takes (the relay knows the message's speed; the rig handle only assumes one).
#[derive(Clone, Default)]
struct TimedPolicy;

impl TxPolicy for TimedPolicy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    fn cw_time(&self, _owner: (), _text: &str) -> Option<Duration> {
        Some(Duration::from_millis(100))
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_cw_hold]
#[tokio::test(start_paused = true)]
async fn the_policys_morse_time_times_every_piece() {
    let (rig, _control) = rig();
    let tx = spawn(rig, TimedPolicy, NoLease, Duration::from_secs(1));
    let from = tokio::time::Instant::now();
    tx.send_cw_queued((), pieces()).await.expect("sent");
    assert_eq!(from.elapsed().as_millis(), 300);
}

/// Panics in `cw_time`, a hook the actor does not catch.
struct DyingPolicy;

impl TxPolicy for DyingPolicy {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    fn cw_time(&self, _owner: (), _text: &str) -> Option<Duration> {
        panic!("cw_time panics on purpose")
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_drop_off]
// Tests [@ANCHOR: radioctl_core_tx_actor_drop_off_drop]
#[tokio::test(start_paused = true)]
async fn an_actor_that_dies_while_keyed_leaves_an_off_behind() {
    let (rig, control) = rig();
    let lease = Lease::default();
    let tx = spawn(rig, DyingPolicy, lease.clone(), Duration::from_secs(1));
    tx.key().await.expect("keyed");
    assert!(control.state().ptt);
    // Morse riding the carrier asks `cw_time`, which takes the actor down.
    let err = tx
        .send_cw_queued((), vec!["e".into()])
        .await
        .expect_err("the actor died");
    assert_eq!(err.kind, ErrorKind::LinkDown);
    settle().await;
    assert!(!control.state().ptt, "the dying actor sent the off");
    assert_eq!(lease.log(), ["acquire 1"], "no read, so no release");
}
