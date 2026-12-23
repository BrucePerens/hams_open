# Story: DMR Reed-Solomon (12, 9) for the full link control (ham_digital_modes)

As the author of the DMR receiver, I want the link control's Reed-Solomon code as one tested module, so that the burst decoder can check and repair the nine link control bytes it takes out of a BPTC block. Written from ETSI TS 102 361-1; the generator and the parity of six messages were checked against the open MMDVM Reed-Solomon encoder (compiled and run for the facts, nothing copied).

### `dmr_rs129_parity` [@ANCHOR: ham_digital_modes:dmr_rs129_parity]

The three unmasked parity bytes for nine link control bytes (GF(256), polynomial 0x11d, generator x^3 + 14 x^2 + 56 x + 64). **Signature:** `pub fn dmr_rs129_parity(lc: &[u8; 9]) -> [u8; 3]`. Verified by `the_parity_matches_the_open_mmdvm_encoder`.

### `dmr_rs129_decode` [@ANCHOR: ham_digital_modes:dmr_rs129_decode]

The nine link control bytes of a 12 byte word whose parity is XOR a mask (`RS129_MASK_VOICE_LC_HEADER` 0x96, `RS129_MASK_TERMINATOR_LC` 0x99, `RS129_MASK_PI_HEADER` 0x69), with the count of corrected bytes; one wrong byte anywhere is corrected, two are refused. **Signature:** `pub fn dmr_rs129_decode(word: &[u8; 12], mask: u8) -> Result<([u8; 9], u8), DmrFecUncorrectable>`. Verified by `any_one_wrong_byte_is_corrected_and_two_are_refused`, `the_mask_must_match_the_burst_kind` and `the_link_control_of_a_published_terminator_burst_has_its_parity_masked_with_0x99`.

### `build_tables` [@ANCHOR: ham_digital_modes:dmr_rs_build_tables]

The antilog and log tables of GF(256) with field polynomial 0x11d (alpha = 2 is primitive). Verified by `the_field_tables_walk_all_255_nonzero_elements`.

### `mul` [@ANCHOR: ham_digital_modes:dmr_rs_mul]

The GF(256) product through the log tables. Verified by `multiplication_is_the_field_product`.
