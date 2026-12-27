# FT8/FT4 shared codec functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `crc14` (crc.rs): CRC-14 of the 77 message bits (one bit per element, 0 or 1): polynomial 0x2757, zero initial value, computed over the 77 bits followed by 19 zero bits (5 pad + 14 augment).
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/crc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_crc14]`)*
- `crc_ok` (crc.rs): True if the 91 bits (77 message bits, 14 CRC bits) carry a correct CRC.
  Verified by `crc_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/crc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_crc_ok]`)*
- `generator` (ldpc.rs): Generator matrix as bit rows (`rows[i][j]` = message bit `j` takes part in parity bit `i`).
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_generator]`)*
- `encode174` (ldpc.rs): Systematic LDPC encode of 77 message bits: message, CRC-14, then 83 parity bits.
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_encode174]`)*
- `bp_decode` (ldpc.rs): Sum-product decode of 174 log-likelihood ratios (positive = bit 1). Returns the 77 message bits of the first codeword that satisfies every parity check and the CRC, within `max_iter` iterations.
  Verified by `bp_decodes_noisy_codewords` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_bp_decode]`)*
- `code_rows` (ldpc.rs): The generator as 91 rows of 174 bits (row `i` is the codeword of info bit `i` alone), 64 bits per word.
  Verified by `osd_recovers_codewords_belief_propagation_cannot` in `daemons/ham_digital_modes/tests/integration/ftx_osd.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_code_rows]`)*
- `osd_decode` (ldpc.rs): Ordered-statistics decode of 174 log-likelihood ratios, the fallback when belief propagation fails: returns the CRC-valid codeword of smallest discrepancy among the most-reliable-basis codeword and its order-1/2 neighbours, with the discrepancy as a fraction of the total |LLR|.
  Verified by `osd_recovers_codewords_belief_propagation_cannot` in `daemons/ham_digital_modes/tests/integration/ftx_osd.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_osd_decode]`)*
- `put` (message.rs): put
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_put]`)*
- `get` (message.rs): get
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_get]`)*
- `pack_call28` (message.rs): Standard call to its 28-bit number (call area digit at position 2 or 3, no leading Q).
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_call28]`)*
- `unpack_call28` (message.rs): Text of a 28-bit call number with no hash table: see `unpack_call28_with`.
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_call28]`)*
- `unpack_call28_with` (message.rs): Text of a 28-bit call number: a standard call, `DE`, `QRZ`, `CQ`, `CQ_nnn`, `CQ_xxxx`; a hashed call is `<CALL>` if `hashes` knows it, else `<...>`. `None` for numbers that are not valid.
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_call28_with]`)*
- `call_field` (message.rs): First word(s) to a call number: a call, `DE`, `QRZ`, `CQ`, `CQ nnn` or `CQ xxxx`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_call_field]`)*
- `grid_index` (message.rs): grid_index
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_grid_index]`)*
- `grid_text` (message.rs): grid_text
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_grid_text]`)*
- `report` (message.rs): report
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_report]`)*
- `pack_standard` (message.rs): Pack a standard (type 1/2) message: `call1 call2 [R] [grid | report | RRR | RR73 | 73]`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_standard]`)*
- `pack_free_text` (message.rs): Free text: up to 13 characters of ` 0-9A-Z+-./?`, as a base-42 number in 71 bits, right-justified.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_free_text]`)*
- `is_hash_token` (message.rs): is_hash_token
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_is_hash_token]`)*
- `hash_inner` (message.rs): The call inside `<...>`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hash_inner]`)*
- `hash_c28` (message.rs): c28 number of a hashed call: the token space above the specials plus its 22-bit hash.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hash_c28]`)*
- `is_standard_call` (message.rs): A standard-shaped call (type 1/2 can carry it as a 28-bit number).
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_is_standard_call]`)*
- `call_slot` (message.rs): A call as a c28 slot of the contest and DXpedition types: a standard call, or a nonstandard one with one inner slash. `<hash>` tokens only when `allow_hash`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_call_slot]`)*
- `lower_c28` (message.rs): c28 number of a call slot: standard call, explicit `<hash>`, or (when `auto`) any other call by its 22-bit hash.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_lower_c28]`)*
- `parse_uint` (message.rs): parse_uint
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_parse_uint]`)*
- `grid6_index` (message.rs): grid6_index
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_grid6_index]`)*
- `grid6_text` (message.rs): grid6_text
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_grid6_text]`)*
- `pack_dxpedition` (message.rs): DXpedition (0.1): `CALL1 RR73; CALL2 <HASHCALL> -08`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_dxpedition]`)*
- `pack_field_day` (message.rs): Field Day (0.3, 0.4): `CALL1 CALL2 [R] 16A EMA`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_field_day]`)*
- `pack_telemetry` (message.rs): Telemetry (0.5): a single word of up to 18 hex digits, the first 23 bits then 24 and 24.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_telemetry]`)*
- `pack_rtty` (message.rs): RTTY Roundup (3): `[TU;] CALL1 CALL2 [R] 579 MA|0013`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_rtty]`)*
- `c11_n58` (message.rs): The 11-character right-justified base-38 number of a nonstandard call.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_c11_n58]`)*
- `pack_nonstandard` (message.rs): Nonstandard call (4): one call too long or odd for 28 bits, the other as a 12-bit hash. `<HASH> CALL [RRR|RR73|73]`, `CALL <HASH> [..]`, or `CQ CALL`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_nonstandard]`)*
- `pack_eu_vhf` (message.rs): EU VHF (5): `<CALL1> <CALL2> [R] 590003 IO91NP`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_eu_vhf]`)*
- `pack77` (message.rs): Pack message text (uppercased, runs of spaces collapsed) into the 77 message bits, trying the message types in WSJT-X's order: DXpedition, Field Day, telemetry, standard calls, RTTY Roundup, nonstandard call, EU VHF, and finally free text up to 13 characters.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack77]`)*
- `snr_text` (message.rs): `+12` / `-08` style report; values of 100 and above print without a sign.
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_snr_text]`)*
- `exchange` (message.rs): exchange
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_exchange]`)*
- `unpack77` (message.rs): Text of the 77 message bits with no hash table: see `unpack77_with`.
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack77]`)*
- `unpack77_with` (message.rs): Text of the 77 message bits, resolving hashed calls through `hashes` and adding the calls this message reveals to it. `None` for WSPR-in-FT8 (0.6), unassigned types, and invalid fields.
  Verified by `messages_wsjtx_refuses_do_not_round_trip` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack77_with]`)*
- `unpack_free_text` (message.rs): unpack_free_text
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_free_text]`)*
- `real_call` (message.rs): A call number that must be a real call (not DE/QRZ/CQ).
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_real_call]`)*
- `unpack_dxpedition` (message.rs): unpack_dxpedition
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_dxpedition]`)*
- `unpack_field_day` (message.rs): unpack_field_day
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_field_day]`)*
- `unpack_standard` (message.rs): unpack_standard
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_standard]`)*
- `unpack_rtty` (message.rs): unpack_rtty
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_rtty]`)*
- `unpack_nonstandard` (message.rs): unpack_nonstandard
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_nonstandard]`)*
- `unpack_eu_vhf` (message.rs): unpack_eu_vhf
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_eu_vhf]`)*
- `ft8_tones` (mod.rs): The 79 FT8 channel tones for message text, or `None` if the text cannot be packed.
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/mod.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft8_tones]`)*
- `call_n58` (hash.rs): The base-38 number of the first 11 characters of a call, left-justified and blank padded.
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_call_n58]`)*
- `hash_call` (hash.rs): Hash of a call to `m` bits: the top `m` bits of the low 64 bits of `47055833459 * n58`.
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hash_call]`)*
- `default` (hash.rs): default
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_default]`)*
- `save` (hash.rs): Remember a call (angle brackets stripped; calls shorter than 3 characters are ignored).
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hashes_save]`)*
- `show` (hash.rs): show
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_show]`)*
- `get10` (hash.rs): `<CALL>` for a 10-bit hash, `<...>` if unknown.
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hashes_get10]`)*
- `get12` (hash.rs): `<CALL>` for a 12-bit hash, `<...>` if unknown.
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hashes_get12]`)*
- `get22` (hash.rs): `<CALL>` for a 22-bit hash, `<...>` if unknown.
  Verified by `hashes_resolve_calls_seen_before_and_only_those` in `daemons/ham_digital_modes/tests/integration/ftx_codec.rs`.
  *(Reference: `src/ftx/hash.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hashes_get22]`)*
