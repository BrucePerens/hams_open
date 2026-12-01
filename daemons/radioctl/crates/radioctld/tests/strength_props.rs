// SPDX-License-Identifier: AGPL-3.0-or-later
//! Guard for the `STRENGTH` calibration tables (Icom, Yaesu, Kenwood): whatever raw reading a rig,
//! a cable or a hostile relay sends (every u16) and whatever model id, the conversion never
//! panics, stays inside -60..=70 dB, and never falls as the reading rises. Exhaustive over the
//! readings, so there is no seed. Nothing here touches a radio.
#![allow(clippy::expect_used, clippy::panic)]

use radioctld::{strength_icom, strength_kenwood, strength_yaesu};

// Tests [@ANCHOR: radioctld_strength_icom_db]
// Tests [@ANCHOR: radioctld_strength_yaesu_db]
// Tests [@ANCHOR: radioctld_strength_kenwood_db]
#[test]
fn every_shipped_rig_converts_every_raw_reading_monotonically_and_in_range() {
    let rigs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rigs");
    let mut ids: Vec<String> = std::fs::read_dir(rigs)
        .expect("rigs")
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".toml").map(str::to_owned)
        })
        .collect();
    ids.extend(["", "icom-", "yaesu-ft-991a ", "\u{0}", "kenwood-ts-590s\n"].map(str::to_owned));
    let fns: [fn(&str, u16) -> Option<i32>; 3] = [
        strength_icom::strength_db,
        strength_yaesu::strength_db,
        strength_kenwood::strength_db,
    ];
    let mut served = 0;
    for id in &ids {
        for f in fns {
            let mut last: Option<i32> = None;
            for raw in 0..=u16::MAX {
                match (f(id, raw), last) {
                    (Some(db), prev) => {
                        assert!((-60..=70).contains(&db), "{id} raw {raw}: {db} dB");
                        if let Some(p) = prev {
                            assert!(db >= p, "{id} raw {raw}: {db} < {p}");
                        }
                        last = Some(db);
                    }
                    (None, prev) => assert!(prev.is_none(), "{id}: served then not at {raw}"),
                }
            }
            served += usize::from(last.is_some());
        }
    }
    assert!(served > 20, "only {served} rig/table pairs served");
}
