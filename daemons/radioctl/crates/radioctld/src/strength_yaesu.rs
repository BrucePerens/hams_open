// SPDX-License-Identifier: AGPL-3.0-or-later
//! UNVERIFIED conversion of the Yaesu newcat S-meter reading (`SM0`, 000 to 255) into decibels
//! relative to S9, Hamlib's `STRENGTH`. No Yaesu CAT manual prints an S-unit scale for `SM0`
//! (they print only the 000 to 255 range), so the points are Hamlib 4.6.2's published per-model
//! tables, read for facts only: the 16-point table of the FT-991, FT-710, FT-891, FT-2000,
//! FT-950, FTDX1200, FTDX3000, FTDX5000 and FTDX9000, the 3-point FT-450 table, the 12-point
//! FTDX101D and FTDX101MP table, and Hamlib's generic 11-point Yaesu table (the FTDX10 has no
//! table of its own there). No radio has checked any of this; the raw reading stays available as
//! `RAWSTR`. A Yaesu rig not listed here does not serve `STRENGTH`.
//!
//! Also Hamlib 4.6.2's `FT817_STR_CAL` (`rigs/yaesu/ft817.c`, facts only) for the FT-817 and
//! FT-818, whose legacy CAT "Read RX Status" byte carries a 4-bit S-meter value (0 to 15; the
//! FT-817ND manual prints no scale for it): 0 is S0 (-54 dB), 9 is S9, 15 is S9+60. The FT-450D
//! shares the FT-450 table (Hamlib registers it as a copy of the FT-450). The FT-857D and FT-897D
//! have the same 4-bit field, but neither their manuals nor Hamlib give a scale, so they stay
//! uncalibrated.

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

const FT817: &[(f64, f64)] = &[
    (0.0, -54.0),
    (1.0, -48.0),
    (2.0, -42.0),
    (3.0, -36.0),
    (4.0, -30.0),
    (5.0, -24.0),
    (6.0, -18.0),
    (7.0, -12.0),
    (8.0, -6.0),
    (9.0, 0.0),
    (10.0, 10.0),
    (11.0, 20.0),
    (12.0, 30.0),
    (13.0, 40.0),
    (14.0, 50.0),
    (15.0, 60.0),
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
/// Decibels relative to S9 for the raw `SM0` reading of the Yaesu newcat rig (or the FT-817 and FT-818 RX status byte) `id`
/// (`yaesu-ft-991a`, ...); `None` for a rig without a table. Unverified estimate.
pub fn strength_db(id: &str, raw: u16) -> Option<i32> {
    let points = match id {
        "yaesu-ft-991a" | "yaesu-ft-710" | "yaesu-ft-891" | "yaesu-ft-2000" | "yaesu-ft-950"
        | "yaesu-ftdx-1200" | "yaesu-ftdx-3000" | "yaesu-ftdx-5000" | "yaesu-ftdx-9000" => STANDARD,
        "yaesu-ft-450" | "yaesu-ft-450d" => FT450,
        "yaesu-ftdx101d" | "yaesu-ftdx-101mp" => FTDX101,
        "yaesu-ftdx10" => GENERIC,
        "yaesu-ft-817" | "yaesu-ft-818" => FT817,
        _ => return None,
    };
    Some(crate::meter_cal::clamped(points, raw).round() as i32)
}
