# Story: DMR Hamming codes and the CACH (ham_digital_modes)

As the author of the DMR receiver, I want the standard's small error-correcting codes and the CACH split as one tested module, so that the burst decoder only maps its bits onto them. Written from ETSI TS 102 361-1; words have the first transmitted bit most significant, data bits first, then parity (systematic). BPTC (196, 96) is here; the burst decoder is not yet. The parity equations, generator rows and CACH bit rule were checked against the open MMDVM sources (read for the facts only, nothing copied); `the_slot_type_of_a_published_terminator_burst_is_colour_code_1_terminator_with_lc` uses a burst the MMDVM firmware publishes.

### `DmrFecUncorrectable` [@ANCHOR: ham_digital_modes:DmrFecUncorrectable]

The syndrome matches no single bit error. Verified by `the_extended_code_refuses_a_double_error`.

### `DmrHamming` [@ANCHOR: ham_digital_modes:DmrHamming]

A code described by its data bit count and the data bits each parity bit covers; the shipped ones are (7, 4, 3), (13, 9, 3), (15, 11, 3), (16, 11, 4) and (17, 12, 3). Verified by `each_code_has_the_stated_length_and_minimum_distance` (exhaustive minimum distance).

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

### `DmrBlock` [@ANCHOR: ham_digital_modes:DmrBlock]

A systematic block code given by the parity of each single data bit; the shipped ones are the slot type Golay (20, 8) and the EMB QR (16, 7, 6). Verified by `the_slot_type_golay_and_the_emb_qr_codes_have_their_distance_and_correct_errors`.

### `DmrBlock::encode` [@ANCHOR: ham_digital_modes:DmrBlock_encode]

The word for the data bits. **Signature:** `pub fn encode(&self, data: u32) -> u32`. Verified by the same test.

### `DmrBlock::decode` [@ANCHOR: ham_digital_modes:DmrBlock_decode]

The data of the unique nearest codeword within the correctable errors, else `DmrFecUncorrectable`. **Signature:** `pub fn decode(&self, word: u32) -> Result<u32, DmrFecUncorrectable>`. Verified by the same test.

### `dmr_slot_type_decode` [@ANCHOR: ham_digital_modes:dmr_slot_type_decode]

Colour code and data type from the 20 slot type bits. **Signature:** `pub fn dmr_slot_type_decode(word: u32) -> Result<(u8, u8), DmrFecUncorrectable>`. Verified by `the_slot_type_of_a_published_terminator_burst_is_colour_code_1_terminator_with_lc`.

### `bptc_196_96_encode` [@ANCHOR: ham_digital_modes:bptc_196_96_encode]

The 196 transmitted bits (25 bytes, last 4 bits zero) of a BPTC block for 12 data bytes: a 13 by 15 matrix with Hamming (15, 11) rows and Hamming (13, 9) columns, interleaved by `a * 181 mod 196`; the bits are the first 98 and last 98 payload bits of a burst. **Signature:** `pub fn bptc_196_96_encode(data: &[u8; 12]) -> [u8; 25]`. Verified by `bptc_encoding_matches_the_open_mmdvm_encoder`: five blocks encoded by the open MMDVM encoder (compiled and run for the facts, nothing copied).

### `bptc_196_96_decode` [@ANCHOR: ham_digital_modes:bptc_196_96_decode]

The 12 data bytes of a BPTC block. Columns and data rows are corrected in up to five passes; the block is refused (`DmrFecUncorrectable`) if a row or column check still fails. **Signature:** `pub fn bptc_196_96_decode(raw: &[u8; 25]) -> Result<[u8; 12], DmrFecUncorrectable>`. Verified by `bptc_decoding_corrects_any_single_bit_error_and_scattered_errors`, `bptc_decoding_refuses_a_block_it_cannot_repair` and `bptc_decodes_the_link_control_of_a_published_terminator_burst`.

### `bptc_data_position` [@ANCHOR: ham_digital_modes:bptc_data_position]

Where the n-th of the 96 data bits sits in the 13 by 15 matrix: row 0 holds 8 (after R(3) and the reserved R(0..2)), rows 1 to 8 hold 11 each, so parity never carries data. Verified by `the_96_data_bits_sit_in_the_first_nine_rows_clear_of_the_reserved_bits`.
