# Yaesu newcat STRENGTH calibration (`radioctld::strength_yaesu`)

Decibels relative to S9 for the newcat `SM0` S-meter reading. No Yaesu CAT manual prints an S-unit scale (only the 000 to 255 range), so the points are Hamlib 4.6.2's published per-model tables, read for facts only. Unverified on a radio.

### `pub fn strength_db(id: &str, raw: u16) -> Option<i32>` [@ANCHOR: radioctl:radioctld_strength_yaesu_db]

Converts the raw `SM0` reading `raw` (0 to 255, capped at 255) of the Yaesu rig whose description id is `id` into decibels relative to S9, the unit of Hamlib's `STRENGTH`. Piecewise linear through the model's points: the 16-point table (S0 -54, S9 at 130, +60 at 255) for the FT-991A, FT-710, FT-891, FT-2000, FT-950, FTDX1200, FTDX3000, FTDX5000 and FTDX9000; three points for the FT-450 (10 is -60, 125 is S9, 240 is +60); twelve for the FTDX101D and FTDX101MP (S9 at 160); Hamlib's generic eleven-point table for the FTDX10. Below the first point or above the last the end value holds. Returns `None` for any other Yaesu rig (the FT-450D among them), which then does not serve `STRENGTH`. Pure, rounds to the nearest dB. Unverified: no radio has checked it.
