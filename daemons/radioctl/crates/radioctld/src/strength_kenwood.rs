// SPDX-License-Identifier: AGPL-3.0-or-later
//! UNVERIFIED conversion of the Kenwood HF `SM` S-meter reading into decibels relative to S9,
//! Hamlib's `STRENGTH`. The PC command references print only the range of the reading (0000 to
//! 0030 on the TS-590S and TS-590SG, 0000 to 0020 on the TS-480, 0000 to 0070 meter dots on the
//! TS-990S) and no S-unit scale, so the points are Hamlib 4.6.2's per-model tables, read for
//! facts only: the TS-590 and TS-570 table (0 is -60, 15 is S9, 30 is +60), the TS-2000 table
//! (the same with 0 at -54), the TS-480 table (11 is S9, 20 is +60) and the TS-990S table (35 is
//! S9, 70 is +60). No radio has checked any of this; the raw reading stays available as
//! `RAWSTR`. A Kenwood rig not listed here (the TS-890S and TS-870S among them, which Hamlib has
//! no table for) does not serve `STRENGTH`.

const TS590: &[(f64, f64)] = &[
    (0.0, -60.0),
    (3.0, -48.0),
    (6.0, -36.0),
    (9.0, -24.0),
    (12.0, -12.0),
    (15.0, 0.0),
    (20.0, 20.0),
    (25.0, 40.0),
    (30.0, 60.0),
];

const TS2000: &[(f64, f64)] = &[
    (0.0, -54.0),
    (3.0, -48.0),
    (6.0, -36.0),
    (9.0, -24.0),
    (12.0, -12.0),
    (15.0, 0.0),
    (20.0, 20.0),
    (25.0, 40.0),
    (30.0, 60.0),
];

const TS480: &[(f64, f64)] = &[
    (0.0, -60.0),
    (3.0, -48.0),
    (5.0, -36.0),
    (7.0, -24.0),
    (9.0, -12.0),
    (11.0, 0.0),
    (14.0, 20.0),
    (17.0, 40.0),
    (20.0, 60.0),
];

const TS990S: &[(f64, f64)] = &[
    (0.0, -54.0),
    (4.0, -48.0),
    (11.0, -36.0),
    (19.0, -24.0),
    (27.0, -12.0),
    (35.0, 0.0),
    (70.0, 60.0),
];

// [@ANCHOR: radioctld_strength_kenwood_db]
/// Decibels relative to S9 for the raw `SM` reading of the Kenwood rig `id` (`kenwood-ts-590s`,
/// ...); `None` for a rig without a table. Unverified estimate.
pub fn strength_db(id: &str, raw: u16) -> Option<i32> {
    let points = match id {
        "kenwood-ts-590s" | "kenwood-ts-590sg" | "kenwood-ts-570s" | "kenwood-ts-570d" => TS590,
        "kenwood-ts-2000" => TS2000,
        "kenwood-ts-480" => TS480,
        "kenwood-ts-990s" => TS990S,
        _ => return None,
    };
    Some(crate::meter_cal::clamped(points, raw).round() as i32)
}
