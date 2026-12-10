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
    let (service, control, _status) = service(shipped("icom-ic-7100"), 19_200);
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
