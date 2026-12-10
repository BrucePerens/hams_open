// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the rigctl command layer answers when the rig lacks a feature or the value is out of range,
//! against virtual rigs over real TCP: split frequency and mode, XIT, functions, second VFO.
#![allow(clippy::expect_used, clippy::panic)]

use crate::common::{config_text, start, Client};

const ENAVAIL: &str = "RPRT -11\n";
const EINVAL: &str = "RPRT -1\n";
const OK: &str = "RPRT 0\n";

// Tests [@ANCHOR: radioctld_service_execute]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn split_frequency_and_mode_follow_the_second_vfo_and_refuse_a_mode_change() {
    let d = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut c = Client::connect(&d).await;
    assert_eq!(c.ask("\\set_split_freq 14100000").await, OK);
    assert_eq!(c.ask("\\get_split_freq").await, "14100000\n");
    assert_eq!(c.ask("\\get_split_mode").await, "CW\n500\n");
    assert_eq!(c.ask("\\get_split_freq_mode").await, "14100000\nCW\n500\n");
    // The transmit mode cannot differ from the receive mode on this rig.
    assert_eq!(c.ask("\\set_split_mode USB 0").await, ENAVAIL);
    assert_eq!(c.ask("\\set_split_freq_mode 14200000 USB 0").await, ENAVAIL);
    assert_eq!(c.ask("\\get_split_freq").await, "14100000\n");
    // The current mode is accepted, and the frequency is applied.
    assert_eq!(c.ask("\\set_split_mode CW 0").await, OK);
    assert_eq!(c.ask("\\set_split_freq_mode 14200000 CW 0").await, OK);
    assert_eq!(c.ask("\\get_split_freq").await, "14200000\n");
    d.stop().await;
}

// Tests [@ANCHOR: radioctld_service_set_split_vfo]
// Tests [@ANCHOR: radioctld_service_split_vfo]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn split_may_only_transmit_on_vfo_b_and_set_vfo_b_needs_a_second_vfo() {
    let d = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut c = Client::connect(&d).await;
    assert_eq!(c.ask("\\set_split_vfo 1 VFOA").await, ENAVAIL);
    assert_eq!(c.ask("\\set_split_vfo 1 VFOB").await, OK);
    assert_eq!(c.ask("\\set_split_vfo 0 VFOA").await, OK);
    d.stop().await;
    // A one-VFO receiver: every split, second-VFO and split-frequency request is not available,
    // but switching split off is a harmless no-op.
    let d = start(&config_text(
        "",
        "pb",
        "ae9rb-peaberry-v1.toml",
        false,
        false,
    ))
    .await;
    let mut c = Client::connect(&d).await;
    for q in [
        "\\set_vfo VFOB",
        "\\set_split_vfo 1 VFOB",
        "\\get_split_freq",
        "\\get_split_mode",
        "\\get_split_freq_mode",
        "\\set_split_freq 14100000",
        "\\set_split_mode USB 0",
    ] {
        assert_eq!(c.ask(q).await, ENAVAIL, "{q}");
    }
    assert_eq!(c.ask("\\set_split_vfo 0 VFOA").await, OK);
    assert_eq!(c.ask("\\get_split_vfo").await, "0\nVFOA\n");
    assert_eq!(c.ask("\\get_vfo").await, "VFOA\n");
    d.stop().await;
}

// Tests [@ANCHOR: radioctld_service_set_rit_offset]
// Tests [@ANCHOR: radioctld_service_rit_offset]
// Tests [@ANCHOR: radioctld_service_get_func]
// Tests [@ANCHOR: radioctld_service_set_func]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn xit_and_rit_are_range_checked_and_unavailable_on_a_rig_without_them() {
    let d = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut c = Client::connect(&d).await;
    assert_eq!(c.ask("\\set_xit 99999").await, EINVAL);
    assert_eq!(c.ask("\\set_xit -10000").await, EINVAL);
    assert_eq!(c.ask("\\get_func XIT").await, "0\n");
    assert_eq!(c.ask("\\set_func XIT 1").await, OK);
    assert_eq!(c.ask("\\set_func BOGUS 1").await, EINVAL);
    assert_eq!(c.ask("\\get_func BOGUS").await, EINVAL);
    d.stop().await;
    let d = start(&config_text(
        "",
        "pb",
        "ae9rb-peaberry-v1.toml",
        false,
        false,
    ))
    .await;
    let mut c = Client::connect(&d).await;
    for q in [
        "\\get_xit",
        "\\set_xit 100",
        "\\set_xit 0",
        "\\get_rit",
        "\\set_rit 100",
        "\\get_func XIT",
        "\\set_func XIT 1",
        "\\get_func RIT",
        "\\set_func RIT 1",
    ] {
        assert_eq!(c.ask(q).await, ENAVAIL, "{q}");
    }
    // An out-of-range offset is a bad argument before it is a missing feature.
    assert_eq!(c.ask("\\set_xit 99999").await, EINVAL);
    d.stop().await;
}

// Tests [@ANCHOR: radioctld_service_execute]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frequency_outside_the_rigs_range_is_refused_and_unsupported_reads_are_not_available() {
    let d = start(&config_text("", "kx3", "elecraft-kx3.toml", false, false)).await;
    let mut c = Client::connect(&d).await;
    assert_eq!(c.ask("\\set_freq 1").await, "RPRT -9\n");
    assert_eq!(c.ask("\\set_freq 99999999999").await, "RPRT -9\n");
    assert_eq!(c.ask("\\get_dcd").await, ENAVAIL);
    d.stop().await;
    let d = start(&config_text(
        "",
        "pb",
        "ae9rb-peaberry-v1.toml",
        false,
        false,
    ))
    .await;
    let mut c = Client::connect(&d).await;
    assert_eq!(c.ask("\\set_freq 99999999999").await, "RPRT -9\n");
    for q in ["\\get_mem", "\\set_mem 1", "\\set_mode LSB 0", "\\get_dcd"] {
        assert_eq!(c.ask(q).await, ENAVAIL, "{q}");
    }
    d.stop().await;
}
