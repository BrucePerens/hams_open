// SPDX-License-Identifier: AGPL-3.0-or-later
//! `l STRENGTH` (decibels relative to S9) for the Icom CI-V rigs whose command guide prints the
//! S-meter scale of `15 02`: 0000 = S0, 0120 = S9, 0241 = S9+60 dB. UNVERIFIED on a radio: the
//! points are the guides' three printed anchors with a straight line between them; Hamlib 4.6.2's
//! IC-7300/IC-9700 tables (read for facts only) agree within 3 dB below S9 and read +64 where the
//! guides print +60. Each rig is a virtual rig whose signal level the test sets from the "front
//! panel"; no serial port and no transmitter is involved.
#![allow(clippy::expect_used, clippy::panic)]

use crate::common;

use common::{config_text, start, Client};
use radioctl_protocols::virtual_rig::PanelChange;

// Tests [@ANCHOR: radioctld_strength_icom_db]
// Tests [@ANCHOR: radioctld_names_strength_db]
// Tests [@ANCHOR: radioctld_names_served_levels]
// Tests [@ANCHOR: radioctld_service_get_level]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn icom_rigs_serve_strength_from_the_printed_s_meter_points() {
    // (description file, raw reading, decibels relative to S9)
    let cases: [(&str, u16, i32); 27] = [
        ("icom-ic-7300.toml", 0, -54),
        ("icom-ic-7300.toml", 120, 0),
        ("icom-ic-7300.toml", 241, 60),
        ("icom-ic-7300.toml", 255, 60),
        ("icom-ic-7610.toml", 0, -54),
        ("icom-ic-7610.toml", 120, 0),
        ("icom-ic-7610.toml", 241, 60),
        ("icom-ic-705.toml", 0, -54),
        ("icom-ic-705.toml", 60, -27),
        ("icom-ic-705.toml", 241, 60),
        ("icom-ic-9700.toml", 0, -54),
        ("icom-ic-9700.toml", 120, 0),
        ("icom-ic-9700.toml", 181, 30),
        ("icom-ic-9700.toml", 241, 60),
        ("icom-ic-7600.toml", 120, 0),
        ("icom-ic-7851.toml", 241, 60),
        // No guide here: Hamlib 4.6.2's per-model points.
        ("icom-ic-7100.toml", 120, 0),
        ("icom-ic-7200.toml", 241, 60),
        ("icom-ic-7700.toml", 0, -54),
        ("icom-ic-7410.toml", 124, 0),
        ("icom-ic-7410.toml", 246, 60),
        ("icom-ic-7000.toml", 120, -6),
        ("icom-ic-7000.toml", 255, 63),
        ("icom-ic-756pro.toml", 124, 4),
        ("icom-ic-756proiii.toml", 0, -60),
        ("icom-ic-751.toml", 129, 0),
        ("icom-ic-751.toml", 255, 60),
    ];
    for (file, raw, want) in cases {
        let daemon = start(&config_text("", "rig", file, false, false)).await;
        let mut client = Client::connect(&daemon).await;
        let rig = daemon.rigs[0].virtual_control.clone().expect("virtual rig");
        rig.front_panel(PanelChange::Signal(raw));
        // The service caches a reading briefly: ask until the new one shows.
        let started = std::time::Instant::now();
        loop {
            let reply = client.ask("l STRENGTH").await;
            if reply.trim() == want.to_string() {
                break;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "{file} raw {raw}: {reply:?}, want {want}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        daemon.stop().await;
    }
}

// Tests [@ANCHOR: radioctld_strength_icom_db]
// Tests [@ANCHOR: radioctld_names_served_levels]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_icom_rig_without_a_table_does_not_serve_strength() {
    // The IC-905 has no table in the manuals here or in Hamlib: STRENGTH stays unserved.
    let daemon = start(&config_text("", "rig", "icom-ic-905.toml", false, false)).await;
    let mut client = Client::connect(&daemon).await;
    assert_eq!(client.ask("l STRENGTH").await, "RPRT -11\n");
    daemon.stop().await;
}
