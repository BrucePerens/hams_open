// SPDX-License-Identifier: AGPL-3.0-or-later
//! UNVERIFIED conversion of the Icom CI-V S-meter reading (`15 02`, 0000 to 0255) into decibels
//! relative to S9, Hamlib's `STRENGTH`. The command guides of the IC-7300, IC-7610, IC-705,
//! IC-9700, IC-7600, IC-7760, IC-7800 and IC-7850/7851 print the same three points (0000 = S0,
//! 0120 = S9, 0241 = S9+60 dB); S0 is -54 dB (nine S-units of 6 dB). The IC-9100 prints S9+60 at
//! 0240 but its description has no signal reading, so it is left out. The scale between the points is not printed; a straight line is used.
//! Hamlib 4.6.2's IC-7300 and IC-9700 tables (read for facts only) have a gentler curve below S9
//! (within 3 dB of this line) and +64 dB at 0241. No radio has checked any of this; the raw
//! reading stays available as `RAWSTR`. Other Icom rigs have no table here and do not serve
//! `STRENGTH`.

// [@ANCHOR: radioctld_strength_icom_db]
/// Decibels relative to S9 for the raw S-meter reading of the Icom rig `id`
/// (`icom-ic-7300`, ...); `None` for a rig whose guide is not covered. Unverified estimate.
pub fn strength_db(id: &str, raw: u16) -> Option<i32> {
    const POINTS: [(f64, f64); 3] = [(0.0, -54.0), (120.0, 0.0), (241.0, 60.0)];
    match id {
        "icom-ic-7300" | "icom-ic-7610" | "icom-ic-705" | "icom-ic-9700" | "icom-ic-7600"
        | "icom-ic-7760" | "icom-ic-7800" | "icom-ic-7851" => {
            Some(crate::meter_cal::clamped(&POINTS, raw).round() as i32)
        }
        _ => None,
    }
}
