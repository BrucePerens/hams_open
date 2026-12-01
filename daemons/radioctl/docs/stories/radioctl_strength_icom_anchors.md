# Icom CI-V STRENGTH calibration (`radioctld::strength_icom`)

Decibels relative to S9 for the CI-V S-meter reading (`15 02`), written from the command guides of the IC-7300, IC-7610, IC-705, IC-9700, IC-7600, IC-7760, IC-7800 and IC-7850/7851; for the IC-7100, IC-7200, IC-7700, IC-7410, IC-7000, IC-756PRO, PROII, PROIII and IC-751, which have no guide here, from Hamlib 4.6.2's per-model tables (read for facts only). Unverified on a radio.

### `pub fn strength_db(id: &str, raw: u16) -> Option<i32>` [@ANCHOR: radioctl:radioctld_strength_icom_db]

Converts the raw S-meter reading `raw` (0 to 255, capped at 255) of the Icom rig whose description id is `id` into decibels relative to S9, the unit of Hamlib's `STRENGTH`. The guides print three points (0000 = S0, 0120 = S9, 0241 = S9+60 dB) and S0 is taken as -54 dB; the reading is a straight line between them and stays at +60 above 241. Hamlib 4.6.2's IC-7300 and IC-9700 tables, read for facts only, agree within 3 dB below S9 and print +64 at 241. The IC-7100, IC-7200 and IC-7700 use the same three points; the IC-7410 has S9 at 124 and +60 at 246; the IC-7000 (14 points), the IC-756PRO family (16 points, S9 near 114) and the IC-751 (16 points) use their Hamlib tables. Returns `None` for any other rig, which then does not serve `STRENGTH`. Pure, rounds to the nearest dB. Unverified: no radio has checked it.
