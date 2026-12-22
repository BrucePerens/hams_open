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
