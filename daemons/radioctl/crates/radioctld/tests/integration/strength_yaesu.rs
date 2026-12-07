// SPDX-License-Identifier: AGPL-3.0-or-later
//! `l STRENGTH` (decibels relative to S9) for the Yaesu newcat rigs. UNVERIFIED on a radio, and
//! not from a Yaesu manual: the CAT manuals print only the `SM0` range (000 to 255) and no
//! S-unit scale. The points are Hamlib 4.6.2's published per-model tables (read for facts only;
//! `ft991.h`, `ft450.h`, `ftdx101.h`, `newcat.c`). Each rig is a virtual rig whose signal level
//! the test sets from the "front panel"; no serial port and no transmitter is involved.
#![allow(clippy::expect_used, clippy::panic)]

use crate::common;

use common::{config_text, start, Client};
use radioctl_protocols::virtual_rig::PanelChange;

// Tests [@ANCHOR: radioctld_strength_yaesu_db]
// Tests [@ANCHOR: radioctld_names_strength_db]
// Tests [@ANCHOR: radioctld_names_served_levels]
// Tests [@ANCHOR: radioctld_service_get_level]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn yaesu_rigs_serve_strength_from_hamlibs_published_points() {
    // (description file, raw SM0 reading, decibels relative to S9)
    let cases: [(&str, u16, i32); 26] = [
        // The common 16-point table (FT-991A and its relatives).
        ("yaesu-ft-991a.toml", 0, -54),
        ("yaesu-ft-991a.toml", 130, 0),
        ("yaesu-ft-991a.toml", 255, 60),
        ("yaesu-ft-991a.toml", 121, -3),
        ("yaesu-ft-710.toml", 130, 0),
        ("yaesu-ft-891.toml", 172, 20),
        ("yaesu-ft-2000.toml", 112, -6),
        ("yaesu-ft-950.toml", 190, 30),
        ("yaesu-ftdx-1200.toml", 130, 0),
        ("yaesu-ftdx-3000.toml", 255, 60),
        ("yaesu-ftdx-5000.toml", 130, 0),
        ("yaesu-ftdx-9000.toml", 130, 0),
        // The FT-450 has three points.
        ("yaesu-ft-450.toml", 10, -60),
        ("yaesu-ft-450.toml", 125, 0),
        ("yaesu-ft-450.toml", 240, 60),
        // The FT-450D shares the FT-450 table.
        ("yaesu-ft-450d.toml", 125, 0),
        ("yaesu-ft-450d.toml", 240, 60),
        // The FT-817 and FT-818 RX status byte: 4 bits, 9 is S9.
        ("yaesu-ft-817.toml", 0, -54),
        ("yaesu-ft-817.toml", 9, 0),
        ("yaesu-ft-817.toml", 15, 60),
        ("yaesu-ft-818.toml", 12, 30),
        // The FTDX101 pair has twelve.
        ("yaesu-ftdx101d.toml", 160, 0),
        ("yaesu-ftdx-101mp.toml", 255, 60),
        // Hamlib's generic Yaesu table, used for the FTDX10.
        ("yaesu-ftdx10.toml", 130, 0),
        ("yaesu-ftdx10.toml", 157, 12),
        ("yaesu-ftdx10.toml", 255, 60),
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

// Tests [@ANCHOR: radioctld_strength_yaesu_db]
// Tests [@ANCHOR: radioctld_names_served_levels]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yaesu_rig_without_a_table_does_not_serve_strength() {
    // Neither the FT-857D and FT-897D manuals nor Hamlib give a scale: STRENGTH stays unserved.
    for file in ["yaesu-ft-857d.toml", "yaesu-ft-897d.toml"] {
        let daemon = start(&config_text("", "rig", file, false, false)).await;
        let mut client = Client::connect(&daemon).await;
        assert_eq!(client.ask("l STRENGTH").await, "RPRT -11\n", "{file}");
        daemon.stop().await;
    }
}
