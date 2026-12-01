// SPDX-License-Identifier: AGPL-3.0-or-later
//! UNVERIFIED conversion of the Icom CI-V S-meter reading (`15 02`, 0000 to 0255) into decibels
//! relative to S9, Hamlib's `STRENGTH`. The command guides of the IC-7300, IC-7610, IC-705,
//! IC-9700, IC-7600, IC-7760, IC-7800 and IC-7850/7851 print the same three points (0000 = S0,
//! 0120 = S9, 0241 = S9+60 dB); S0 is -54 dB (nine S-units of 6 dB). The IC-9100 prints S9+60 at
//! 0240 but its description has no signal reading, so it is left out. The scale between the points is not printed; a straight line is used.
//! Hamlib 4.6.2's IC-7300 and IC-9700 tables (read for facts only) have a gentler curve below S9
//! (within 3 dB of this line) and +64 dB at 0241. No radio has checked any of this; the raw
//! reading stays available as `RAWSTR`.
//!
//! The rigs below have no command guide here, so their points are Hamlib 4.6.2's per-model
//! tables (`rigs/icom/ic7000.c`, `ic7100.c`, `ic7200.c`, `ic7410.c`, `ic7700.c`, `ic756.c`,
//! `ic751.c`), read for facts only: the IC-7100, IC-7200 and IC-7700 use the same three points
//! as above, the IC-7410 has S9 at 124 and +60 at 246, and the IC-7000, IC-756PRO, PROII and
//! PROIII and IC-751 have longer tables. Other Icom rigs have no table here and do not serve
//! `STRENGTH`.

const IC7000: &[(f64, f64)] = &[
    (0.0, -54.0),
    (5.0, -29.0),
    (15.0, -27.0),
    (43.0, -22.0),
    (68.0, -17.0),
    (92.0, -12.0),
    (120.0, -6.0),
    (141.0, 2.0),
    (162.0, 13.0),
    (182.0, 25.0),
    (202.0, 38.0),
    (222.0, 47.0),
    (241.0, 57.0),
    (255.0, 63.0),
];

const IC7410: &[(f64, f64)] = &[(0.0, -54.0), (124.0, 0.0), (246.0, 60.0)];

const IC756PRO: &[(f64, f64)] = &[
    (0.0, -60.0),
    (14.0, -52.0),
    (29.0, -44.0),
    (44.0, -36.0),
    (60.0, -28.0),
    (75.0, -20.0),
    (91.0, -12.0),
    (107.0, -4.0),
    (124.0, 4.0),
    (141.0, 12.0),
    (158.0, 20.0),
    (175.0, 28.0),
    (192.0, 36.0),
    (210.0, 44.0),
    (228.0, 52.0),
    (247.0, 60.0),
];

const IC751: &[(f64, f64)] = &[
    (3.0, -52.0),
    (12.0, -48.0),
    (33.0, -42.0),
    (45.0, -36.0),
    (60.0, -30.0),
    (73.0, -24.0),
    (86.0, -18.0),
    (100.0, -12.0),
    (115.0, -6.0),
    (129.0, 0.0),
    (160.0, 10.0),
    (186.0, 20.0),
    (208.0, 30.0),
    (226.0, 40.0),
    (241.0, 50.0),
    (255.0, 60.0),
];

// [@ANCHOR: radioctld_strength_icom_db]
/// Decibels relative to S9 for the raw S-meter reading of the Icom rig `id`
/// (`icom-ic-7300`, ...); `None` for a rig without a table. Unverified estimate.
pub fn strength_db(id: &str, raw: u16) -> Option<i32> {
    const POINTS: [(f64, f64); 3] = [(0.0, -54.0), (120.0, 0.0), (241.0, 60.0)];
    let points: &[(f64, f64)] = match id {
        "icom-ic-7300" | "icom-ic-7610" | "icom-ic-705" | "icom-ic-9700" | "icom-ic-7600"
        | "icom-ic-7760" | "icom-ic-7800" | "icom-ic-7851" | "icom-ic-7100" | "icom-ic-7200"
        | "icom-ic-7700" => &POINTS,
        "icom-ic-7000" => IC7000,
        "icom-ic-7410" => IC7410,
        "icom-ic-756pro" | "icom-ic-756proii" | "icom-ic-756proiii" => IC756PRO,
        "icom-ic-751" => IC751,
        _ => return None,
    };
    Some(crate::meter_cal::clamped(points, raw).round() as i32)
}
