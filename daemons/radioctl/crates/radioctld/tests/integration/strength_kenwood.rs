// SPDX-License-Identifier: AGPL-3.0-or-later
//! `l STRENGTH` (decibels relative to S9) for the Kenwood HF rigs with a Hamlib S-meter table.
//! UNVERIFIED on a radio. The Kenwood PC command references print only the `SM` range (0000 to
//! 0030 on the TS-590S/SG, 0000 to 0020 on the TS-480, 0000 to 0070 dots on the TS-990S) and no
//! S-unit scale, so the points are Hamlib 4.6.2's per-model tables (read for facts only;
//! `ts590.c`, `ts570.c`, `ts2000.c`, `ts480.c`, `ts990s.c`). Each rig is a virtual rig whose
//! signal level the test sets from the "front panel"; no serial port and no transmitter is
//! involved.
#![allow(clippy::expect_used, clippy::panic)]

use crate::common;

use common::{config_text, start, Client};
use radioctl_protocols::virtual_rig::PanelChange;

// Tests [@ANCHOR: radioctld_strength_kenwood_db]
// Tests [@ANCHOR: radioctld_names_strength_db]
// Tests [@ANCHOR: radioctld_names_served_levels]
// Tests [@ANCHOR: radioctld_service_get_level]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kenwood_rigs_serve_strength_from_hamlibs_published_points() {
    // (description file, raw SM reading, decibels relative to S9)
    let cases: [(&str, u16, i32); 17] = [
        ("kenwood-ts-590s.toml", 0, -60),
        ("kenwood-ts-590s.toml", 15, 0),
        ("kenwood-ts-590s.toml", 30, 60),
        ("kenwood-ts-590s.toml", 17, 8),
        ("kenwood-ts-590sg.toml", 15, 0),
        ("kenwood-ts-570s.toml", 15, 0),
        ("kenwood-ts-570d.toml", 25, 40),
        ("kenwood-ts-2000.toml", 0, -54),
        ("kenwood-ts-2000.toml", 15, 0),
        ("kenwood-ts-2000.toml", 30, 60),
        ("kenwood-ts-480.toml", 11, 0),
        ("kenwood-ts-480.toml", 20, 60),
        ("kenwood-ts-480.toml", 12, 7),
        ("kenwood-ts-990s.toml", 0, -54),
        ("kenwood-ts-990s.toml", 35, 0),
        ("kenwood-ts-990s.toml", 70, 60),
        ("kenwood-ts-990s.toml", 71, 60),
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

// Tests [@ANCHOR: radioctld_strength_kenwood_db]
// Tests [@ANCHOR: radioctld_names_served_levels]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kenwood_rig_without_a_table_does_not_serve_strength() {
    // Hamlib has no S-meter table for the TS-890S or TS-870S: STRENGTH stays unserved.
    for file in ["kenwood-ts-890s.toml", "kenwood-ts-870s.toml"] {
        let daemon = start(&config_text("", "rig", file, false, false)).await;
        let mut client = Client::connect(&daemon).await;
        assert_eq!(client.ask("l STRENGTH").await, "RPRT -11\n", "{file}");
        daemon.stop().await;
    }
}
