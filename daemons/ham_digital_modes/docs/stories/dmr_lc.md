# Story: who is talking on DMR (ham_digital_modes)

As an operator listening through a DMR master link, I want to see who is calling and their talker alias, without needing the voice to be decoded. No vocoder is involved. Layouts checked against the open MMDVM host; `an_embedded_lc_from_the_mmdvm_encoder_decodes` uses bursts its encoder produced.

### `DmrLc` [@ANCHOR: ham_digital_modes:DmrLc]

Group call, private call, a talker alias block, or another opcode (any non-standard feature set ID is "other"). Verified by `an_embedded_lc_from_the_mmdvm_encoder_decodes`.

### `dmr_lc_parse` [@ANCHOR: ham_digital_modes:dmr_lc_parse]

Parses nine full link control bytes. **Signature:** `pub fn dmr_lc_parse(lc: &[u8; 9]) -> DmrLc`. Verified by `an_embedded_lc_from_the_mmdvm_encoder_decodes`.

### `DmrTalkerAlias` [@ANCHOR: ham_digital_modes:DmrTalkerAlias]

The header and continuation blocks of one alias. Verified by `the_talker_alias_formats_decode_once_all_their_blocks_are_in`.

### `DmrTalkerAlias::add` [@ANCHOR: ham_digital_modes:DmrTalkerAlias_add]

Adds a block and gives the alias once the blocks its length needs are in (7 bit, ISO 8859-1, UTF-8, UTF-16BE); control characters are removed. Verified by `the_talker_alias_formats_decode_once_all_their_blocks_are_in`.

### `DmrEmb` [@ANCHOR: ham_digital_modes:DmrEmb]

Colour code, privacy bit, LCSS and the 32 bit fragment of a voice burst B to F. Verified by `an_embedded_lc_from_the_mmdvm_encoder_decodes`.

### `dmr_emb_decode` [@ANCHOR: ham_digital_modes:dmr_emb_decode]

Decodes the QR (16,7) EMB around the fragment. **Signature:** `pub fn dmr_emb_decode(b: &[u8; 33]) -> Result<DmrEmb, DmrFecUncorrectable>`. Verified by `an_embedded_lc_from_the_mmdvm_encoder_decodes`.

### `DmrEmbeddedLc` [@ANCHOR: ham_digital_modes:DmrEmbeddedLc]

The fragments collected so far. Verified by `an_embedded_lc_from_the_mmdvm_encoder_decodes`.

### `DmrEmbeddedLc::add` [@ANCHOR: ham_digital_modes:DmrEmbeddedLc_add]

Adds a fragment; after four in order, deinterleaves, repairs each Hamming (16,11,4) row and checks column parity and the 5 bit checksum. Verified by `one_wrong_bit_is_repaired_and_damage_or_disorder_is_not_accepted`.

### `DmrCallEvent` [@ANCHOR: ham_digital_modes:DmrCallEvent]

A new caller on a slot, or the talker alias. Verified by `a_stream_reports_its_caller_and_then_its_talker_alias`.

### `DmrCalls` [@ANCHOR: ham_digital_modes:DmrCalls]

State for both time slots; a new stream ID starts a slot afresh. Verified by `a_stream_reports_its_caller_and_then_its_talker_alias`.

### `DmrCalls::on_data` [@ANCHOR: ham_digital_modes:DmrCalls_on_data]

Takes each voice/data packet from the master link and gives what was learned from it. Verified by `a_stream_reports_its_caller_and_then_its_talker_alias`.

### `decode_embedded` [@ANCHOR: ham_digital_modes:decode_embedded]

Deinterleaves the 128 bits and checks them. Verified by `an_embedded_lc_from_the_mmdvm_encoder_decodes`.
