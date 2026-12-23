# Story: DMR burst decoder skeleton (ham_digital_modes)

As the author of the DMR receiver, I want one function that takes a 33 byte burst to its sync kind, colour code, data type and decoded link control or control bytes, so that the demodulator and the master link only have to deliver bursts. Written from ETSI TS 102 361-1; the sync patterns were checked against the open MMDVM definitions (read for the facts, nothing copied) and `the_published_terminator_burst_decodes_end_to_end` uses the burst the MMDVM firmware publishes. Voice frames, the data rates and the embedded signalling are not decoded yet.

### `DmrSync` [@ANCHOR: ham_digital_modes:DmrSync]

The eight 48 bit sync patterns (base station, mobile and the two direct mode slots, each voice or data). Verified by `every_sync_pattern_is_found_even_with_a_few_wrong_bits`.

### `dmr_sync_detect` [@ANCHOR: ham_digital_modes:dmr_sync_detect]

The nearest sync pattern in bits 108 to 156, up to five wrong bits. **Signature:** `pub fn dmr_sync_detect(b: &[u8; 33]) -> Option<DmrSync>`. Verified by `every_sync_pattern_is_found_even_with_a_few_wrong_bits`.

### `DmrDataType` [@ANCHOR: ham_digital_modes:DmrDataType]

The eleven data types of the slot type (PI header, voice LC header, terminator with LC, CSBK, MBC header and continuation, data header, rate 1/2, 3/4 and 1 data, idle). Verified by `the_published_terminator_burst_decodes_end_to_end` and `control_bursts_report_their_crc`.

### `DmrPayload` [@ANCHOR: ham_digital_modes:DmrPayload]

Link control (nine bytes and the corrected count), control bytes with their CRC verdict, or undecoded. Verified by `link_control_bursts_carry_their_masked_parity` and `control_bursts_report_their_crc`.

### `DmrBurst` [@ANCHOR: ham_digital_modes:DmrBurst]

Sync, colour code and data type, payload. Verified by `the_published_terminator_burst_decodes_end_to_end`.

### `dmr_burst_decode` [@ANCHOR: ham_digital_modes:dmr_burst_decode]

Decodes a burst with a data sync: slot type (Golay), then for the link control types the BPTC block and Reed-Solomon with the type's mask, for CSBK, MBC header and data header the BPTC block and the masked CRC. A voice or missing sync, and the other data types, come back `Undecoded`; an unrepairable slot type or block is `DmrFecUncorrectable`. **Signature:** `pub fn dmr_burst_decode(b: &[u8; 33]) -> Result<DmrBurst, DmrFecUncorrectable>`. Verified by `the_published_terminator_burst_decodes_end_to_end`, `link_control_bursts_carry_their_masked_parity`, `control_bursts_report_their_crc` and `voice_and_unsynced_bursts_are_left_undecoded_and_a_ruined_block_is_refused`.
