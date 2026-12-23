# Story: DMR Hamming codes and the CACH (ham_digital_modes)

As the author of the DMR receiver, I want the standard's small error-correcting codes and the CACH split as one tested module, so that the burst decoder only maps its bits onto them. Written from ETSI TS 102 361-1; words have the first transmitted bit most significant, data bits first, then parity (systematic). Hamming (17, 12, 3), the 20-bit slot type Golay code, the EMB QR code and BPTC (196, 96) are not here yet.

### `DmrFecUncorrectable` [@ANCHOR: ham_digital_modes:DmrFecUncorrectable]

The syndrome matches no single bit error. Verified by `the_extended_code_refuses_a_double_error`.

### `DmrHamming` [@ANCHOR: ham_digital_modes:DmrHamming]

A code described by its data bit count and the data bits each parity bit covers; the shipped ones are (7, 4, 3), (13, 9, 3), (15, 11, 3) and (16, 11, 4). Verified by `each_code_has_the_stated_length_and_minimum_distance` (exhaustive minimum distance).

### `DmrHamming::bits` [@ANCHOR: ham_digital_modes:DmrHamming_bits]

Word length in bits. Verified by `each_code_has_the_stated_length_and_minimum_distance`.

### `DmrHamming::encode` [@ANCHOR: ham_digital_modes:DmrHamming_encode]

The word for the data bits. **Signature:** `pub fn encode(&self, data: u32) -> u32`. Verified by `each_code_has_the_stated_length_and_minimum_distance`.

### `DmrHamming::decode` [@ANCHOR: ham_digital_modes:DmrHamming_decode]

The data bits and the number of corrected bit errors (0 or 1), or `DmrFecUncorrectable`. **Signature:** `pub fn decode(&self, word: u32) -> Result<(u32, u8), DmrFecUncorrectable>`. Verified by `a_single_bit_error_anywhere_is_corrected`.

### `DmrCach` [@ANCHOR: ham_digital_modes:DmrCach]

The CACH fields: access type, timeslot, link control start/stop and 17 bits of short link control. Verified by `a_cach_round_trips_and_survives_one_bad_tact_bit`.

### `dmr_cach_decode` [@ANCHOR: ham_digital_modes:dmr_cach_decode]

Cuts a 24-bit CACH into its fields; the seven TACT bits (positions 0, 4, 8, 12, 14, 18, 22) are a Hamming (7, 4) word and one bad bit there is corrected. **Signature:** `pub fn dmr_cach_decode(cach: u32) -> Result<DmrCach, DmrFecUncorrectable>`. Verified by `a_cach_round_trips_and_survives_one_bad_tact_bit`.

### `dmr_cach_encode` [@ANCHOR: ham_digital_modes:dmr_cach_encode]

The 24-bit CACH for the fields. **Signature:** `pub fn dmr_cach_encode(c: &DmrCach) -> u32`. Verified by `a_cach_round_trips_and_survives_one_bad_tact_bit`.
