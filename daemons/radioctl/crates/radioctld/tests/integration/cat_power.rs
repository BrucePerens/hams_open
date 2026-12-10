// SPDX-License-Identifier: AGPL-3.0-or-later
//! `\set_powerstat` and `\get_powerstat` in front of virtual radios: the CAT power-off goes dark,
//! the power-on wakes the radio, a radio without the capability keeps answering `ENAVAIL`, and
//! `\get_powerstat` reports what the radio can tell. Nothing but virtual rigs is switched.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::engine::ProtocolEngine;
use radioctl_core::rig::{spawn_current, RigOptions};
use radioctl_core::rigfile;
use radioctl_core::serial::LinkStatus;
use radioctl_protocols::conformance::engine_for;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctld::command::Command;
use radioctld::reply::{Body, EINVAL, ENAVAIL};
use radioctld::service::{RigService, ServiceConfig};
use tokio::runtime::Handle;
use tokio::sync::watch;

fn shipped(id: &str) -> RigDescription {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../rigs")
        .join(format!("{id}.toml"));
    rigfile::parse(&std::fs::read_to_string(path).expect("read"))
        .expect("loads")
        .description
}

fn service(
    desc: RigDescription,
    baud: u32,
) -> (RigService, VirtualRigControl, watch::Sender<LinkStatus>) {
    let (status_tx, status_rx) = watch::channel(LinkStatus::Connected {
        port: PathBuf::from("/dev/ttyUSB0"),
        generation: 1,
    });
    let radio = VirtualRig::from_description(&desc).expect("virtual rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), radio, Duration::ZERO);
    let mut options = RigOptions {
        link_watch: Some(status_rx),
        ..RigOptions::default()
    };
    options.poll.enabled = false;
    let mut engine = engine_for(&desc).expect("engine");
    engine.set_line_baud(baud);
    let rig = spawn_current(engine, stream, options).expect("spawn");
    let config = ServiceConfig {
        vfo_mode: false,
        cache_max_age: Duration::from_millis(1),
        request_timeout: Duration::from_millis(600),
        hamlib_model: 1,
        rx_low_hz: 30_000,
        rx_high_hz: 74_800_000,
        tx_power_mw: 100_000,
    };
    (RigService::new(rig, desc, config), control, status_tx)
}

fn power_status(body: Body) -> String {
    match body {
        Body::Fields(fields) => fields[0].1.clone(),
        other => panic!("expected a field, got {other:?}"),
    }
}

// Tests [@ANCHOR: radioctld_service_set_power_stat]
// Tests [@ANCHOR: radioctld_service_get_power_stat]
#[tokio::test]
async fn a_radio_without_the_capability_keeps_enavail_and_reports_the_link() {
    let (service, control, _status) = service(shipped("icom-ic-7300"), 19_200);
    for state in [0, 1] {
        let err = service
            .execute(1, &Command::SetPowerStat(state), None)
            .await
            .expect_err("no power-control");
        assert_eq!(err, ENAVAIL);
    }
    assert!(control.state().powered);
    let got = service
        .execute(1, &Command::GetPowerStat, None)
        .await
        .expect("get");
    assert_eq!(power_status(got), "1");
}

#[tokio::test]
async fn civ_power_off_then_on_through_the_service() {
    let (service, control, _status) = service(shipped("icom-ic-9700"), 19_200);
    for bad in [2, 7, -1] {
        let err = service
            .execute(1, &Command::SetPowerStat(bad), None)
            .await
            .expect_err("refused");
        assert_eq!(err, if bad == 2 { ENAVAIL } else { EINVAL });
    }
    service
        .execute(1, &Command::SetPowerStat(0), None)
        .await
        .expect("off");
    assert!(!control.state().powered);
    // CI-V cannot read the power state: the answer is what was commanded here.
    let got = service
        .execute(1, &Command::GetPowerStat, None)
        .await
        .expect("get");
    assert_eq!(power_status(got), "0");

    let started = std::time::Instant::now();
    service
        .execute(1, &Command::SetPowerStat(1), None)
        .await
        .expect("on");
    assert!(started.elapsed() >= Duration::from_secs(3), "the boot wait");
    assert!(control.state().powered);
    let got = service
        .execute(1, &Command::GetPowerStat, None)
        .await
        .expect("get");
    assert_eq!(power_status(got), "1");
}

#[tokio::test]
async fn kenwood_power_state_is_read_with_ps_and_a_silent_radio_is_off() {
    let (service, control, _status) = service(shipped("kenwood-ts-590sg"), 115_200);
    let got = service
        .execute(1, &Command::GetPowerStat, None)
        .await
        .expect("get");
    assert_eq!(power_status(got), "1", "PS; answered PS1;");
    service
        .execute(1, &Command::SetPowerStat(0), None)
        .await
        .expect("off");
    assert!(!control.state().powered);
    let got = service
        .execute(1, &Command::GetPowerStat, None)
        .await
        .expect("get");
    assert_eq!(
        power_status(got),
        "0",
        "a radio that does not answer is off"
    );
    service
        .execute(1, &Command::SetPowerStat(1), None)
        .await
        .expect("on");
    assert!(control.state().powered);
    let got = service
        .execute(1, &Command::GetPowerStat, None)
        .await
        .expect("get");
    assert_eq!(power_status(got), "1");
}

use radioctl_core::rig::TransmitPermit;

fn keyed_service(
    id: &str,
    baud: u32,
) -> (RigService, VirtualRigControl, watch::Sender<LinkStatus>) {
    let (service, control, status) = service(shipped(id), baud);
    service
        .rig()
        .open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    (service, control, status)
}

// Tests [@ANCHOR: radioctld_service_set_power_stat]
// Tests [@ANCHOR: radioctld_service_answers]
#[tokio::test]
async fn power_on_from_another_client_leaves_a_keyed_radio_alone() {
    let (service, control, _status) = keyed_service("kenwood-ts-590sg", 115_200);
    service
        .execute(1, &Command::SetPtt(1), None)
        .await
        .expect("client 1 keys");
    assert!(control.state().ptt);
    let before = control.bytes_received();
    let started = std::time::Instant::now();
    service
        .execute(2, &Command::SetPowerStat(1), None)
        .await
        .expect("on");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a wake sequence would hold the rig's queue for its waits while client 1 is keyed"
    );
    // At most the PS; probe: no dummy byte, no PS1;.
    assert!(control.bytes_received() - before <= 3, "no wake bytes");
    assert!(control.state().ptt && control.state().powered);
    assert_eq!(service.ptt_owner(), Some(1));
}

// Tests [@ANCHOR: radioctld_service_set_power_stat]
#[tokio::test]
async fn power_off_while_keyed_unkeys_through_the_owner_first() {
    let (service, control, _status) = keyed_service("kenwood-ts-590sg", 115_200);
    service
        .execute(1, &Command::SetPtt(1), None)
        .await
        .expect("client 1 keys");
    service
        .execute(2, &Command::SetPowerStat(0), None)
        .await
        .expect("off while keyed is allowed");
    assert!(!control.state().powered);
    assert_eq!(service.ptt_owner(), None, "the owner's claim is gone");
}

// Tests [@ANCHOR: radioctld_service_set_power_stat]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_clients_command_queued_behind_a_wake_is_not_confused_by_it() {
    let (service, control, _status) = service(shipped("kenwood-ts-590sg"), 115_200);
    let service = std::sync::Arc::new(service);
    service
        .execute(1, &Command::SetPowerStat(0), None)
        .await
        .expect("off");
    let waking = {
        let s = service.clone();
        tokio::spawn(async move { s.execute(1, &Command::SetPowerStat(1), None).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Client 2 asks while the wake sequence holds the queue: it times out, it does not get a
    // wrong answer.
    let during = service.execute(2, &Command::GetFreq, None).await;
    assert!(during.is_err(), "{during:?}");
    waking.await.expect("join").expect("on");
    assert!(control.state().powered);
    let after = service
        .execute(2, &Command::GetFreq, None)
        .await
        .expect("freq after the wake");
    match after {
        Body::Fields(f) => assert!(f[0].1.parse::<u64>().is_ok(), "{f:?}"),
        other => panic!("{other:?}"),
    }
}
