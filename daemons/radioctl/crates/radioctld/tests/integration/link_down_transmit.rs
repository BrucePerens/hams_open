// SPDX-License-Identifier: AGPL-3.0-or-later
//! The service in front of a virtual IC-7300 whose serial link drops while the transmit gate is
//! open: every command that can put RF on the air is refused with an I/O error before anything
//! is queued or claimed, and keying works again once the link returns. Nothing is keyed that is not a virtual
//! rig, and every test ends with it unkeyed.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::rig::{spawn_current, RigOptions, TransmitPermit};
use radioctl_core::serial::LinkStatus;
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctld::command::Command;
use radioctld::reply::{Body, EIO};
use radioctld::service::{RigService, ServiceConfig};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::sleep;

fn port(generation: u32) -> LinkStatus {
    LinkStatus::Connected {
        port: PathBuf::from("/dev/ttyUSB0"),
        generation,
    }
}

fn service() -> (RigService, VirtualRigControl, watch::Sender<LinkStatus>) {
    let (status_tx, status_rx) = watch::channel(port(1));
    let desc = RigDescription::ic7300();
    let radio = VirtualRig::from_description(&desc).expect("virtual rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), radio, Duration::ZERO);
    let mut options = RigOptions {
        link_watch: Some(status_rx),
        ..RigOptions::default()
    };
    options.poll.enabled = false;
    let rig = spawn_current(
        CivEngine::new(desc.clone()).expect("engine"),
        stream,
        options,
    )
    .expect("spawn");
    let config = ServiceConfig {
        vfo_mode: false,
        cache_max_age: Duration::from_secs(1),
        request_timeout: Duration::from_secs(5),
        hamlib_model: 3073,
        rx_low_hz: 30_000,
        rx_high_hz: 74_800_000,
        tx_power_mw: 100_000,
    };
    (RigService::new(rig, desc, config), control, status_tx)
}

// Tests [@ANCHOR: radioctld_service_check_transmit]
// Tests [@ANCHOR: radioctld_service_key]
// Tests [@ANCHOR: radioctld_service_send_morse]
// Tests [@ANCHOR: radioctld_service_disconnect]
#[tokio::test(start_paused = true)]
async fn a_key_or_morse_with_the_link_down_is_refused_unclaimed_and_works_again_when_it_returns() {
    let (service, control, status) = service();
    service
        .rig()
        .open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    assert!(
        service.rig().link_up(),
        "the gate is open and the link is up to begin with"
    );
    status
        .send(LinkStatus::Reconnecting {
            attempt: 1,
            last_error: "no such device".into(),
        })
        .expect("send");
    sleep(Duration::from_millis(10)).await;
    assert!(!service.rig().link_up());
    let before = control.bytes_received();

    let key = service.execute(1, &Command::SetPtt(1), None).await;
    assert_eq!(key.expect_err("a key with the link down"), EIO);
    let morse = service
        .execute(1, &Command::SendMorse("CQ".into()), None)
        .await;
    assert_eq!(morse.expect_err("Morse with the link down"), EIO);
    sleep(Duration::from_millis(100)).await;
    assert_eq!(service.stats().transmit_refused, 2);
    assert_eq!(service.ptt_owner(), None, "a refused key claims nothing");
    assert_eq!(
        control.bytes_received(),
        before,
        "a refused command put nothing on the wire"
    );
    assert!(!control.state().ptt);

    // The link comes back: the same client keys, owns the transmitter, and its departure unkeys.
    status.send(port(2)).expect("send");
    sleep(Duration::from_millis(100)).await;
    assert!(service.rig().link_up());
    assert!(matches!(
        service.execute(1, &Command::SetPtt(1), None).await,
        Ok(Body::Done)
    ));
    assert!(control.state().ptt);
    assert_eq!(service.ptt_owner(), Some(1));
    service.disconnect(1).await;
    assert!(!control.state().ptt, "the departing owner unkeys the rig");
    assert_eq!(service.ptt_owner(), None);
}

// Tests [@ANCHOR: radioctld_service_tx]
// Tests [@ANCHOR: radioctld_service_key]
// Tests [@ANCHOR: radioctld_service_unkey]
// Tests [@ANCHOR: radioctl_core_handle_off_epoch]
#[tokio::test(start_paused = true)]
async fn an_unkey_from_another_client_beats_a_key_that_was_already_on_its_way() {
    let (service, control, _status) = service();
    let service = std::sync::Arc::new(service);
    service
        .rig()
        .open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    // Warm up so the transmit frequency is known, then leave the rig unkeyed.
    service
        .execute(1, &Command::SetPtt(1), None)
        .await
        .expect("warm-up key");
    service
        .execute(1, &Command::SetPtt(0), None)
        .await
        .expect("warm-up unkey");
    control.set_reply_delay(Duration::from_secs(2));
    // A slow read keeps the actor busy, so client 1's key waits in the normal queue.
    let read = {
        let service = service.clone();
        tokio::spawn(async move {
            service
                .rig()
                .execute_within(radioctl_core::op::Op::GetMode, Duration::from_secs(30))
                .await
        })
    };
    sleep(Duration::from_millis(10)).await;
    // Client 1's key starts (it reads the off epoch first, then waits on the slow rig); client 2's
    // unkey is requested before that key's command reaches the actor's queue.
    let key = {
        let service = service.clone();
        tokio::spawn(async move { service.execute(1, &Command::SetPtt(1), None).await })
    };
    sleep(Duration::from_millis(10)).await;
    let unkey = {
        let service = service.clone();
        tokio::spawn(async move { service.execute(2, &Command::SetPtt(0), None).await })
    };
    let _ = read.await;
    let _ = unkey.await.expect("join");
    let key = key.await.expect("join");
    control.set_reply_delay(Duration::ZERO);
    sleep(Duration::from_secs(10)).await;
    assert!(!control.state().ptt, "the rig ends unkeyed: {key:?}");
    assert_eq!(service.ptt_owner(), None, "and nobody owns it");
}

// Tests [@ANCHOR: radioctld_service_gate_policy]
// Tests [@ANCHOR: radioctld_service_gate_policy_ok]
#[tokio::test(start_paused = true)]
async fn closing_the_gate_while_keyed_unkeys_within_a_second() {
    let (service, control, _status) = service();
    service
        .rig()
        .open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    service
        .execute(1, &Command::SetPtt(1), None)
        .await
        .expect("key");
    assert!(control.state().ptt);
    service.rig().close_transmit_gate();
    sleep(Duration::from_millis(1500)).await;
    assert!(
        !control.state().ptt,
        "the actor's recheck sees the closed gate and unkeys"
    );
}

#[tokio::test(start_paused = true)]
async fn morse_goes_through_the_actor_and_the_rig_is_unkeyed_when_the_text_is_over() {
    let (service, control, _status) = service();
    service
        .rig()
        .open_transmit_gate(TransmitPermit::new("test: virtual rig only"));
    service
        .execute(1, &Command::SendMorse("CQ".into()), None)
        .await
        .expect("morse");
    assert_eq!(control.state().cw_sent, ["CQ"]);
    sleep(Duration::from_secs(30)).await;
    assert!(!control.state().ptt);
    service.disconnect(1).await;
    assert!(!control.state().ptt);
}
