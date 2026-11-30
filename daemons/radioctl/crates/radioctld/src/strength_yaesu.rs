// SPDX-License-Identifier: AGPL-3.0-or-later
//! UNVERIFIED conversion of the Yaesu newcat S-meter reading (`SM0`, 000 to 255) into decibels
//! relative to S9, Hamlib's `STRENGTH`. No Yaesu CAT manual prints an S-unit scale for `SM0`
//! (they print only the 000 to 255 range), so the points are Hamlib 4.6.2's published per-model
//! tables, read for facts only: the 16-point table of the FT-991, FT-710, FT-891, FT-2000,
//! FT-950, FTDX1200, FTDX3000, FTDX5000 and FTDX9000, the 3-point FT-450 table, the 12-point
//! FTDX101D and FTDX101MP table, and Hamlib's generic 11-point Yaesu table (the FTDX10 has no
//! table of its own there). No radio has checked any of this; the raw reading stays available as
//! `RAWSTR`. A Yaesu rig not listed here does not serve `STRENGTH`.

const STANDARD: &[(f64, f64)] = &[
    (0.0, -54.0),
    (12.0, -48.0),
    (27.0, -42.0),
    (40.0, -36.0),
    (55.0, -30.0),
    (65.0, -24.0),
    (80.0, -18.0),
    (95.0, -12.0),
    (112.0, -6.0),
    (130.0, 0.0),
    (150.0, 10.0),
    (172.0, 20.0),
    (190.0, 30.0),
    (220.0, 40.0),
    (240.0, 50.0),
    (255.0, 60.0),
];

const FT450: &[(f64, f64)] = &[(10.0, -60.0), (125.0, 0.0), (240.0, 60.0)];

const FTDX101: &[(f64, f64)] = &[
    (0.0, -60.0),
    (17.0, -54.0),
    (25.0, -48.0),
    (34.0, -42.0),
    (51.0, -36.0),
    (68.0, -30.0),
    (85.0, -24.0),
    (102.0, -18.0),
    (119.0, -12.0),
    (136.0, -6.0),
    (160.0, 0.0),
    (255.0, 60.0),
];

const GENERIC: &[(f64, f64)] = &[
    (0.0, -54.0),
    (26.0, -42.0),
    (51.0, -30.0),
    (81.0, -18.0),
    (105.0, -9.0),
    (130.0, 0.0),
    (157.0, 12.0),
    (186.0, 25.0),
    (203.0, 35.0),
    (237.0, 50.0),
    (255.0, 60.0),
];

// [@ANCHOR: radioctld_strength_yaesu_db]
/// Decibels relative to S9 for the raw `SM0` reading of the Yaesu newcat rig `id`
/// (`yaesu-ft-991a`, ...); `None` for a rig without a table. Unverified estimate.
pub fn strength_db(id: &str, raw: u16) -> Option<i32> {
    let points = match id {
        "yaesu-ft-991a" | "yaesu-ft-710" | "yaesu-ft-891" | "yaesu-ft-2000" | "yaesu-ft-950"
        | "yaesu-ftdx-1200" | "yaesu-ftdx-3000" | "yaesu-ftdx-5000" | "yaesu-ftdx-9000" => STANDARD,
        "yaesu-ft-450" => FT450,
        "yaesu-ftdx101d" | "yaesu-ftdx-101mp" => FTDX101,
        "yaesu-ftdx10" => GENERIC,
        _ => return None,
    };
    Some(crate::meter_cal::clamped(points, raw).round() as i32)
}
