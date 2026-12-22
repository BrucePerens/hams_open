# JT65 decoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `rs_decode` (decode.rs): Reed-Solomon decode of a received word in transmission order with known-bad positions as erasures; the corrected word and the number of unerased wrong symbols, or none.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_rs_decode]`)*
- `unpack_message` (decode.rs): The message text for 12 message symbols; none for callsign forms this implementation does not unpack.
  Verified by `messages_unpack_to_what_was_packed` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_unpack_message]`)*
- `Decoded` (decode.rs): One decoded transmission. Fields: `text` the message (with ` OOO` when flagged), `frequency_hz` the sync tone, `start_s` the start of the first symbol, `sync_ratio` the sync strength (sync-tone energy over data-time energy at that frequency), `errors` the corrected unerased symbols, `erasures` the erased symbols.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_decoded]`)*
- `decode_audio` (decode.rs): Decode every JT65 transmission in the audio whose sync tone lies in the band and starts within the allowed time; hard-decision tone detection with least-certain symbols erased.
  Verified by `decodes_in_noise_at_minus_20_and_minus_22_db` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_decode_audio]`)*
- `interleave_inverse_for_decode` (mod.rs): The code word symbols in transmission order again, from the 63 received (Gray decoded) symbols: the inverse of `interleave`.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_interleave_inverse_for_decode]`)*
- `gf_div` (decode.rs): Quotient in GF(64); zero for a zero numerator.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_gf_div]`)*
- `poly_mul` (decode.rs): Product of two polynomials over GF(64).
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_poly_mul]`)*
- `syndromes` (decode.rs): The 51 syndromes of a received word, its value at alpha^3 to alpha^53.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_syndromes]`)*
- `berlekamp_massey` (decode.rs): Berlekamp-Massey: the shortest connection polynomial (lowest power first) that generates the sequence.
  Verified by `erasures_cost_half_of_what_errors_cost` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_berlekamp_massey]`)*
- `call_char` (decode.rs): The character a callsign digit value 0..=35 stands for; a blank otherwise.
  Verified by `messages_unpack_to_what_was_packed` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_call_char]`)*
- `unpack_call` (decode.rs): The callsign (or CQ, QRZ, DE) a 28-bit number stands for; none for the values this implementation does not unpack.
  Verified by `messages_unpack_to_what_was_packed` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_unpack_call]`)*
- `unpack_grid` (decode.rs): The grid or report field a 16-bit number stands for.
  Verified by `messages_unpack_to_what_was_packed` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_unpack_grid]`)*
- `tone_energy` (decode.rs): Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_tone_energy]`)*
- `find_candidates` (decode.rs): Frame offsets and frequencies of candidate transmissions: (sync strength, first-symbol sample, sync tone Hz, flag).
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:jt65_find_candidates]`)*
