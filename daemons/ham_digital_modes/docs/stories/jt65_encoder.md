# JT65 encoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `rs_encode` (mod.rs): The 63 symbols of the Reed-Solomon (63,12) code word for 12 message symbols, parity first, then the message symbols.
  Verified by `every_code_word_has_the_51_generator_roots` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_rs_encode]`)*
- `interleave` (mod.rs): Reorder the 63 code word symbols for transmission: a 7 by 9 matrix read by columns written by rows.
  Verified by `interleave_is_a_permutation_that_moves_neighbours_nine_apart` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_interleave]`)*
- `pack_message` (mod.rs): The 12 message symbols for a message text, and whether it carried the ` OOO` flag.
  Verified by `case_and_extra_blanks_do_not_matter_and_free_text_keeps_13_characters` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_pack_message]`)*
- `channel_tones` (mod.rs): The 126 tones of a transmission for 12 message symbols: code word, interleave, Gray code, sync tone 0 elsewhere.
  Verified by `sync_is_tone_zero_on_63_places_and_the_flag_swaps_the_phase` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_channel_tones]`)*
- `encode_message` (mod.rs): The 126 tones of a message text.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_encode_message]`)*
- `waveform` (mod.rs): The audio of the tones: constant-amplitude phase-continuous tones at f0 + tone * baud * multiplier.
  Verified by `the_audio_is_126_symbols_long_and_the_tones_sit_where_the_spacing_puts_them` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_waveform]`)*
- `field_powers` (mod.rs): Powers of the generator of GF(64), built at compile time into the exp table.
  Verified by `every_code_word_has_the_51_generator_roots` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_field_powers]`)*
- `gf_mul` (mod.rs): Product in GF(64) by the log and exp tables.
  Verified by `every_code_word_has_the_51_generator_roots` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_gf_mul]`)*
- `mul_alpha_power` (mod.rs): `c` times alpha^`e` in GF(64).
  Verified by `every_code_word_has_the_51_generator_roots` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_mul_alpha_power]`)*
- `generator` (mod.rs): The 52 coefficients of the Reed-Solomon generator polynomial, the product of (x - alpha^k) for k = 3..=53.
  Verified by `every_code_word_has_the_51_generator_roots` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_generator]`)*
- `char_code` (mod.rs): The value 0..=36 of a message character (digits, letters, blank) for callsign packing; none for any other character.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_char_code]`)*
- `parse_int` (mod.rs): A signed decimal integer with an optional sign; none for anything else.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_parse_int]`)*
- `grid_number` (mod.rs): The grid square of a four-character locator as the packed 15-bit number (centre of its subsquare, longitude west, truncated).
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_grid_number]`)*
- `pack_call` (mod.rs): Pack one callsign into 28 bits; none if it is not a standard callsign (so the message is free text).
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_pack_call]`)*
- `pack_grid` (mod.rs): Pack the grid or report field into 15 bits; none if it is neither (the message is then free text).
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_pack_grid]`)*
- `pack_text` (mod.rs): Pack free text (the first 13 characters) into the two callsign numbers and the 16-bit grid number with its text flag.
  Verified by `case_and_extra_blanks_do_not_matter_and_free_text_keeps_13_characters` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_pack_text]`)*
- `pack_normalised` (mod.rs): The 12 message symbols for a message already upper-cased and single-spaced, with the CQ rewrites applied.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_pack_normalised]`)*

## Compound callsigns

A callsign with one `/` is sent as the protocol's type 2 to 5 where it fits (`docs/references/JT65_SPEC.md`), and
refused otherwise: [@ANCHOR: ham_digital_modes:jt65_pack_compound], [@ANCHOR: ham_digital_modes:JtCompoundExt],
[@ANCHOR: ham_digital_modes:jt_compound_prefixes], [@ANCHOR: ham_digital_modes:jt_compound_split],
[@ANCHOR: ham_digital_modes:jt_compound_base37], [@ANCHOR: ham_digital_modes:jt_compound_lead],
[@ANCHOR: ham_digital_modes:jt_compound_read_lead], [@ANCHOR: ham_digital_modes:jt_compound_grid_field],
[@ANCHOR: ham_digital_modes:jt_compound_read_grid], [@ANCHOR: ham_digital_modes:jt_compound_join].
