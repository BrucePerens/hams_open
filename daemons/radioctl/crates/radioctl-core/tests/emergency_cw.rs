// SPDX-License-Identifier: AGPL-3.0-or-later
//! The process-wide Morse stop. Its own test program: the stop reaches every actor in the process.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::error::ErrorKind;
use radioctl_core::poll::PollConfig;
use radioctl_core::rig::{spawn_current, RigHandle, RigOptions, TransmitPermit};
use radioctl_core::tx_actor::{spawn, stop_all_cw, KeyState, NoLease, TxPolicy};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::VirtualRig;
use tokio::runtime::Handle;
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

struct Open;

impl TxPolicy for Open {
    type Owner = ();
    async fn check(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
    async fn recheck(&self, _rig: &RigHandle, _owner: ()) -> Result<(), String> {
        Ok(())
    }
}

// Tests [@ANCHOR: radioctl_core_tx_actor_stop_all_cw]
// Tests [@ANCHOR: radioctl_core_tx_actor_emergency_cw_stops]
// Tests [@ANCHOR: radioctl_core_tx_actor_emergency_stopped]
// Tests [@ANCHOR: radioctl_core_tx_actor_stop_morse]
#[tokio::test(start_paused = true)]
async fn one_call_stops_the_morse_of_every_actor_and_leaves_carriers() {
    let (rig_a, _a) = rig();
    let (rig_b, b) = rig();
    let sending = spawn(rig_a, Open, NoLease, Duration::from_secs(1));
    let keyed = spawn(rig_b, Open, NoLease, Duration::from_secs(1));
    keyed.key().await.expect("carrier");
    let mut waiting = Vec::new();
    for tx in [&sending, &sending, &keyed] {
        let tx = tx.clone();
        waiting.push(tokio::spawn(async move {
            tx.send_cw_queued((), vec!["E".into(); 3]).await
        }));
    }
    sleep(Duration::from_millis(50)).await;
    assert_eq!(sending.state(), KeyState::Cw);
    // From a thread outside the runtime, as a signal or panic path would be.
    std::thread::spawn(stop_all_cw).join().expect("stopped");
    for message in waiting {
        let err = message.await.expect("task").expect_err("stopped");
        assert_eq!(err.kind, ErrorKind::Superseded);
    }
    sleep(Duration::from_millis(50)).await;
    assert_eq!(sending.state(), KeyState::Idle);
    assert_eq!(keyed.state(), KeyState::Keyed);
    assert!(b.state().ptt, "the carrier stays up");
    sending.send_cw("E").await.expect("works again afterwards");
}
