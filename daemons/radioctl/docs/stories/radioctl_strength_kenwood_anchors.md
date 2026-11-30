# Kenwood HF STRENGTH calibration (`radioctld::strength_kenwood`)

Decibels relative to S9 for the Kenwood `SM` S-meter reading. The PC command references print only the range of the reading, so the points are Hamlib 4.6.2's per-model tables, read for facts only. Unverified on a radio.

### `pub fn strength_db(id: &str, raw: u16) -> Option<i32>` [@ANCHOR: radioctl:radioctld_strength_kenwood_db]

Converts the raw `SM` reading `raw` of the Kenwood rig whose description id is `id` into decibels relative to S9, the unit of Hamlib's `STRENGTH`. Piecewise linear through the model's points: the TS-590S, TS-590SG, TS-570S and TS-570D (0 is -60, 15 is S9, 30 is +60), the TS-2000 (the same but 0 is -54), the TS-480 (0 to 20: 11 is S9, 20 is +60) and the TS-990S (0 to 70 dots: 35 is S9, 70 is +60). A reading beyond the last point holds the last value. Returns `None` for any other Kenwood rig (Hamlib has no table for the TS-890S or TS-870S), which then does not serve `STRENGTH`. Pure, rounds to the nearest dB. Unverified: no radio has checked it.
