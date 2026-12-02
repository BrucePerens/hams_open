// SPDX-License-Identifier: AGPL-3.0-or-later
//! A PTT read that cannot be trusted never reads as "unkeyed" to the station interlock: a
//! timeout, an I/O error and garbage on the line are each an unknown keyed state that refuses an
//! RF-path switch, and the legacy Yaesu rigs, whose PTT answer is one unframed byte, are believed
//! unkeyed only after two agreeing reads. Everything runs on virtual rigs over in-memory streams;
//! nothing here keys a transmitter.
#![allow(clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::rig::{spawn_current, RigHandle, RigOptions};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::spawn_virtual_rig;
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctl_protocols::yaesu_legacy::YaesuLegacyEngine;
use radioctl_station::channel::{Switchboard, VirtualBank};
use radioctl_station::error::StationErrorKind;
use radioctl_station::model::{ChannelId, DeviceId, StationDef};
use radioctl_station::station::{KeyState, KeyedSource, Station};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;

const STATION: &str = r#"
[[channels]]
id = "radio_pwr"
type = "power"
driver = "bank"
line = 0
safe = "off"
[[channels]]
id = "ant"
type = "selector"
ways = 2
driver = "bank"
line = 2
[[devices]]
id = "rig"
kind = "radio"
power = { source = "channel", channel = "radio_pwr" }
"#;

fn station_for(handle: &RigHandle) -> (Station, VirtualBank) {
    let def = StationDef::from_toml(STATION).expect("def");
    let bank = VirtualBank::new();
    let mut board = Switchboard::new();
    for c in def.channels.clone() {
        board
            .add_channel(c, Arc::new(bank.clone()))
            .expect("channel");
    }
    let src: Arc<dyn KeyedSource> = Arc::new(handle.clone());
    let station = Station::new(def, Arc::new(board), vec![src], None).expect("station");
    (station, bank)
}

fn no_poll() -> RigOptions {
    RigOptions {
        poll: radioctl_core::poll::PollConfig {
            enabled: false,
            ..radioctl_core::poll::PollConfig::default()
        },
        ..RigOptions::default()
    }
}

/// Asserts that an antenna switch is refused as an unknown keyed state and moved nothing.
async fn assert_blocked_unknown(station: &Station, bank: &VirtualBank) {
    let err = station
        .select(&ChannelId("ant".into()), 1)
        .await
        .expect_err("an unreadable PTT state must block switching");
    assert_eq!(err.kind, StationErrorKind::KeyedUnknown, "{err:?}");
    assert!(!bank.line(2), "the relay must not have moved");
}

/// After a lost answer the actor still owes that command a reply and takes the next answer to be
/// it, so the first read after the fault clears may still come back unknown; that is the safe
/// direction. Reads until the state is `want`, at most ten times.
async fn settle(handle: &RigHandle, want: KeyState) {
    for _ in 0..10 {
        if handle.key_state().await == want {
            return;
        }
    }
    panic!("the rig did not read {want:?} again after the fault cleared");
}

/// A CI-V rig that is a virtual IC-7300, with the control that injects faults.
fn virtual_ic7300() -> (RigHandle, radioctl_protocols::io::VirtualRigControl) {
    let desc = RigDescription::ic7300();
    let rig = VirtualRig::from_description(&desc).expect("rig");
    let (stream, control) = spawn_virtual_rig(&Handle::current(), rig, Duration::ZERO);
    let handle =
        spawn_current(CivEngine::new(desc).expect("engine"), stream, no_poll()).expect("spawn");
    (handle, control)
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
// Tests [@ANCHOR: radioctl_station_station_guard_action]
#[tokio::test(start_paused = true)]
async fn a_ptt_read_that_times_out_is_unknown_and_blocks_switching_until_it_reads_again() {
    let (handle, control) = virtual_ic7300();
    let (station, bank) = station_for(&handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    // every answer is lost on the way back: the read times out, retries and gives up
    control.drop_replies(1000);
    assert_eq!(handle.key_state().await, KeyState::Unknown);
    assert_blocked_unknown(&station, &bank).await;
    // answers return: the rig is read unkeyed and the switch goes through
    control.drop_replies(0);
    settle(&handle, KeyState::Unkeyed).await;
    station
        .select(&ChannelId("ant".into()), 1)
        .await
        .expect("readable and unkeyed");
    assert!(bank.line(2));
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
#[tokio::test(start_paused = true)]
async fn a_truncated_ptt_reply_is_unknown_and_blocks_switching() {
    let (handle, control) = virtual_ic7300();
    let (station, bank) = station_for(&handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    // the frame never ends: the last byte is cut off every time
    control.truncate_replies(1000);
    assert_eq!(handle.key_state().await, KeyState::Unknown);
    assert_blocked_unknown(&station, &bank).await;
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
#[tokio::test(start_paused = true)]
async fn line_noise_instead_of_a_ptt_answer_is_unknown_and_blocks_switching() {
    let (near, mut far) = tokio::io::duplex(256);
    tokio::spawn(async move {
        let mut buf = [0u8; 64];
        while let Ok(n) = far.read(&mut buf).await {
            if n == 0
                || far
                    .write_all(&[0x13, 0x37, 0xFF, 0x00, 0xA5, 0xFD])
                    .await
                    .is_err()
            {
                break;
            }
        }
    });
    let handle = spawn_current(
        CivEngine::new(RigDescription::ic7300()).expect("engine"),
        near,
        no_poll(),
    )
    .expect("spawn");
    let (station, bank) = station_for(&handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    assert_eq!(handle.key_state().await, KeyState::Unknown);
    assert_blocked_unknown(&station, &bank).await;
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
#[tokio::test(start_paused = true)]
async fn an_io_error_on_the_ptt_read_is_unknown_and_blocks_switching() {
    // the link is up when the interlock asks; the write then fails because the far end is gone
    let (near, far) = tokio::io::duplex(256);
    let handle = spawn_current(
        CivEngine::new(RigDescription::ic7300()).expect("engine"),
        near,
        no_poll(),
    )
    .expect("spawn");
    let (station, bank) = station_for(&handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    drop(far);
    assert_eq!(handle.key_state().await, KeyState::Unknown);
    assert_blocked_unknown(&station, &bank).await;
}

/// A legacy FT-817 whose answer to every TX-status read (`F7`) is the next scripted byte, or
/// nothing when the script says `None` or has run out. Counts the reads.
struct Ft817 {
    handle: RigHandle,
    script: Arc<Mutex<VecDeque<Option<u8>>>>,
    reads: Arc<AtomicUsize>,
}

fn ft817(script: &[Option<u8>]) -> Ft817 {
    let desc = radioctl_core::rigfile::parse(include_str!("../../../rigs/yaesu-ft-817.toml"))
        .expect("ft-817")
        .description;
    let script = Arc::new(Mutex::new(script.iter().copied().collect::<VecDeque<_>>()));
    let reads = Arc::new(AtomicUsize::new(0));
    let (near, mut far) = tokio::io::duplex(256);
    let (task_script, task_reads) = (Arc::clone(&script), Arc::clone(&reads));
    tokio::spawn(async move {
        let mut block = [0u8; 5];
        while far.read_exact(&mut block).await.is_ok() {
            if block[4] != 0xF7 {
                continue;
            }
            task_reads.fetch_add(1, Ordering::SeqCst);
            let next = task_script.lock().expect("script").pop_front().flatten();
            if let Some(byte) = next {
                if far.write_all(&[byte]).await.is_err() {
                    break;
                }
            }
        }
    });
    let handle = spawn_current(
        YaesuLegacyEngine::new(desc).expect("engine"),
        near,
        no_poll(),
    )
    .expect("spawn");
    Ft817 {
        handle,
        script,
        reads,
    }
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
// Tests [@ANCHOR: radioctl_core_handle_ptt_unframed]
#[tokio::test(start_paused = true)]
async fn an_unframed_ptt_byte_is_unkeyed_only_after_two_agreeing_reads() {
    // bit 7 set is receiving, clear is transmitting
    let rig = ft817(&[Some(0x80), Some(0x80)]);
    assert!(rig.handle.ptt_unframed());
    assert_eq!(rig.handle.key_state().await, KeyState::Unkeyed);
    assert_eq!(rig.reads.load(Ordering::SeqCst), 2, "two reads for unkeyed");
    // a rig with a framed answer is believed after one
    let (ic, _control) = virtual_ic7300();
    assert!(!ic.ptt_unframed());
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
// Tests [@ANCHOR: radioctl_station_station_guard_action]
#[tokio::test(start_paused = true)]
async fn one_corrupted_unframed_byte_cannot_pass_for_unkeyed() {
    // the first byte is the transmitting rig's status with bit 7 flipped; the second is true
    let rig = ft817(&[Some(0x80), Some(0x00)]);
    let (station, bank) = station_for(&rig.handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    let err = station
        .select(&ChannelId("ant".into()), 1)
        .await
        .expect_err("the second read says keyed");
    assert_eq!(err.kind, StationErrorKind::Refused, "{err:?}");
    assert!(!bank.line(2));
    // the corruption the other way round is keyed at once, with no second read needed
    *rig.script.lock().expect("script") = VecDeque::from([Some(0x00), Some(0x80)]);
    let before = rig.reads.load(Ordering::SeqCst);
    assert_eq!(rig.handle.key_state().await, KeyState::Keyed);
    assert_eq!(rig.reads.load(Ordering::SeqCst), before + 1);
}

// Tests [@ANCHOR: radioctl_station_rig_key_state]
// Tests [@ANCHOR: radioctl_station_station_guard_action]
#[tokio::test(start_paused = true)]
async fn an_unframed_ptt_second_read_that_fails_is_unknown_and_blocks_switching() {
    let rig = ft817(&[Some(0x80), None]);
    let (station, bank) = station_for(&rig.handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    assert_blocked_unknown(&station, &bank).await;
    // a rig whose reads agree lets the switch through
    let rig = ft817(&[Some(0xF0); 64]);
    let (station, bank) = station_for(&rig.handle);
    station
        .power_on(&DeviceId("rig".into()))
        .await
        .expect("radio on");
    station
        .select(&ChannelId("ant".into()), 1)
        .await
        .expect("two unkeyed reads");
    assert!(bank.line(2));
}
