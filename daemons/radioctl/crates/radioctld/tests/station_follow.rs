// SPDX-License-Identifier: AGPL-3.0-or-later
//! The daemon hosts a station from its configuration: the selectors of `[[band_routes]]` follow the
//! active transmit frequency of a virtual TS-590SG served through the production start path, in
//! simplex and in split, and wait while the rig is keyed (the transmit gate is opened only for the
//! virtual rig's own PTT, nothing real keys).
#![allow(clippy::expect_used, clippy::panic)]

mod common;
#[path = "../../../testdir.rs"]
mod testdir;

use std::path::Path;
use std::time::Duration;

use common::{config_text, start};
use radioctl_core::op::Op;
use radioctl_core::rig::TransmitPermit;
use radioctl_core::units::{Hz, Vfo};
use radioctl_station::model::{ChannelId, Value};
use radioctld::config::Config;
use radioctld::daemon::Daemon;

const DEFINITION: &str = "[[channels]]\nid = \"ant\"\ntype = \"selector\"\nways = 2\n\
    driver = \"bank\"\nline = 0\n\
    [[band_routes]]\nchannel = \"ant\"\nlow_hz = 14000000\nhigh_hz = 14350000\nport = 1\n\
    [[band_routes]]\nchannel = \"ant\"\nlow_hz = 7000000\nhigh_hz = 7300000\nport = 2\n";

fn station_text(dir: &Path, definition: &str, driver: &str) -> String {
    let file = dir.join("station.toml");
    std::fs::write(&file, definition).expect("write definition");
    let rig = config_text("", "ts590", "kenwood-ts-590sg.toml", false, false);
    format!(
        "[station]\ndefinition = {:?}\n{driver}\n{rig}",
        file.display().to_string()
    )
}

const VIRTUAL_BANK: &str = "[[station.driver]]\nkind = \"virtual\"\nname = \"bank\"\n";

async fn way(daemon: &Daemon) -> Option<Value> {
    daemon
        .station
        .as_ref()
        .expect("hosted station")
        .station
        .board()
        .known(&ChannelId("ant".into()))
        .expect("known")
}

async fn wait_for_way(daemon: &Daemon, port: u32) {
    for _ in 0..250 {
        if way(daemon).await == Some(Value::Port(port)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!(
        "selector never reached way {port}, is {:?}",
        way(daemon).await
    );
}

// Tests [@ANCHOR: radioctld_station_start]
// Tests [@ANCHOR: radioctld_station_hosted]
// Tests [@ANCHOR: radioctld_station_stop]
// Tests [@ANCHOR: radioctld_station_load_definition]
// Tests [@ANCHOR: radioctld_station_build_driver]
// Tests [@ANCHOR: radioctld_daemon_start]
// Tests [@ANCHOR: radioctld_daemon_stop]
// Tests [@ANCHOR: radioctl_d_config_station_config]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hosted_selector_follows_the_active_transmit_frequency_of_a_served_rig() {
    let dir = testdir::TestDir::new("station_follow");
    let daemon = start(&station_text(&dir, DEFINITION, VIRTUAL_BANK)).await;
    let rig = daemon.rigs[0].service.rig().clone();

    rig.set_frequency(Vfo::A, Hz(14_100_000)).await.expect("A");
    rig.set_frequency(Vfo::B, Hz(7_100_000)).await.expect("B");
    wait_for_way(&daemon, 1).await;

    // Split: the transmit VFO is B (40 m), so the selector moves although the receive VFO is on 20 m.
    rig.execute(Op::SetSplit(true)).await.expect("split");
    wait_for_way(&daemon, 2).await;

    // Keyed in split on 40 m, then split off (transmit moves back to 20 m): refused while keyed.
    rig.open_transmit_gate(TransmitPermit::new("station follow test"));
    rig.set_ptt(true).await.expect("key");
    rig.execute(Op::SetSplit(false)).await.expect("simplex");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(way(&daemon).await, Some(Value::Port(2)));
    rig.set_ptt(false).await.expect("unkey");
    wait_for_way(&daemon, 1).await;
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_station_stop]
// A stopped station no longer follows: the selector stays where it was when the followers ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_station_leaves_its_selector_where_it_was() {
    let dir = testdir::TestDir::new("station_follow_stop");
    let mut daemon = start(&station_text(&dir, DEFINITION, VIRTUAL_BANK)).await;
    let rig = daemon.rigs[0].service.rig().clone();
    rig.set_frequency(Vfo::A, Hz(14_100_000)).await.expect("A");
    wait_for_way(&daemon, 1).await;
    let hosted = daemon.station.take().expect("hosted station");
    let station = std::sync::Arc::clone(&hosted.station);
    hosted.stop();
    rig.set_frequency(Vfo::A, Hz(7_100_000))
        .await
        .expect("40 m");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        station
            .board()
            .known(&ChannelId("ant".into()))
            .expect("known"),
        Some(Value::Port(1))
    );
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctl_station_band_follow_tx_frequency]
// A switch refused because ANOTHER rig is keyed is no event of the rig that follows: it must still
// go through once the other rig unkeys.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_refused_while_another_rig_is_keyed_goes_through_when_it_unkeys() {
    let dir = testdir::TestDir::new("station_follow_other");
    let definition = DEFINITION.replace("ways = 2\n", "ways = 2\nrig = \"ts590\"\n");
    let other = config_text("", "other", "kenwood-ts-590sg.toml", false, false);
    let daemon = start(&format!(
        "{}\n{other}",
        station_text(&dir, &definition, VIRTUAL_BANK)
    ))
    .await;
    let rig = daemon.rigs[0].service.rig().clone();
    let other = daemon.rigs[1].service.rig().clone();

    rig.set_frequency(Vfo::A, Hz(14_100_000)).await.expect("A");
    wait_for_way(&daemon, 1).await;
    other.open_transmit_gate(TransmitPermit::new("station follow test"));
    other.set_ptt(true).await.expect("key the other rig");
    rig.set_frequency(Vfo::A, Hz(7_100_000))
        .await
        .expect("40 m");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(way(&daemon).await, Some(Value::Port(1)));
    other.set_ptt(false).await.expect("unkey the other rig");
    wait_for_way(&daemon, 2).await;
    daemon.stop().await;
}

// Tests [@ANCHOR: radioctld_config_station_config]
// Tests [@ANCHOR: radioctl_d_config_station_section]
// Tests [@ANCHOR: radioctl_d_config_station_driver_section]
// Tests [@ANCHOR: radioctl_d_config_station_driver_kind]
// Tests [@ANCHOR: radioctl_d_config_station_driver_config]
#[test]
fn the_station_section_is_validated() {
    let rig = config_text("", "ts590", "kenwood-ts-590sg.toml", false, false);
    let parse = |station: &str| Config::parse(&format!("{station}\n{rig}"), Path::new("/etc/r"));
    let ok = parse(&format!(
        "[station]\ndefinition = \"st.toml\"\n{VIRTUAL_BANK}"
    ))
    .expect("ok");
    let station = ok.station.expect("station");
    assert_eq!(station.definition, Path::new("/etc/r/st.toml"));
    assert_eq!(station.drivers.len(), 1);
    let twice = parse(&format!(
        "[station]\ndefinition = \"s\"\n{VIRTUAL_BANK}{VIRTUAL_BANK}"
    ))
    .expect_err("twice");
    assert!(twice.contains("used twice"), "{twice}");
    let many = parse(
        "[station]\ndefinition = \"s\"\n[[station.driver]]\nkind = \"shelly\"\nname = \"b\"\n\
         address = \"192.168.1.5\"\nrelays = 40\n",
    )
    .expect_err("relays");
    assert!(many.contains("1..=32"), "{many}");
}

// Tests [@ANCHOR: radioctld_station_load_definition]
#[test]
fn a_definition_naming_a_missing_driver_or_rig_is_refused() {
    let dir = testdir::TestDir::new("station_follow_bad");
    let check = |definition: &str, driver: &str| {
        let text = station_text(&dir, definition, driver);
        let config = Config::parse(&text, Path::new(".")).expect("config");
        radioctld::station::load_definition(&config, config.station.as_ref().expect("station"))
            .expect_err("refused")
    };
    let missing = check(
        DEFINITION,
        "[[station.driver]]\nkind = \"virtual\"\nname = \"other\"\n",
    );
    assert!(missing.contains("no [[station.driver]]"), "{missing}");
    let on_other_rig = DEFINITION.replace("line = 0\n", "line = 0\nrig = \"kx3\"\n");
    let unknown = check(&on_other_rig, VIRTUAL_BANK);
    assert!(unknown.contains("not a [[rig]]"), "{unknown}");
}
