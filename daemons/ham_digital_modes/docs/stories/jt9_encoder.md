# JT9 encoder functions and the shared JT code (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `convolutional_encode` (jt_code.rs): The 206 code bits for 12 message symbols followed by 31 zero bits, constraint length 32, rate 1/2.
  Verified by `the_code_is_linear_and_an_input_bit_shows_up_in_both_outputs_at_once` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt_code.rs` -> `[@ANCHOR: ham_digital_modes:jt_code_convolutional_encode]`)*
- `interleave` (jt_code.rs): Reorder the 206 code bits for transmission by the 8-bit bit-reversal permutation.
  Verified by `the_interleaver_is_a_permutation_and_bit_reversal_sends_bit_one_to_128` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt_code.rs` -> `[@ANCHOR: ham_digital_modes:jt_code_interleave]`)*
- `encode_bits` (jt_code.rs): The 206 transmitted bits for 12 message symbols: encoded, then interleaved.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt_code.rs` -> `[@ANCHOR: ham_digital_modes:jt_code_encode_bits]`)*
- `pack_symbols` (jt65/mod.rs): The 12 message symbols as JT9 and JT4 pack a message: one-word messages are free text and a trailing ` OOO` after two or more words is dropped.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:jt65_pack_symbols]`)*
- `channel_tones` (jt9.rs): The 85 tones for 12 message symbols: tone 0 at the 16 sync positions, Gray coded 3-bit groups as tones 1 to 8 elsewhere.
  Verified by `sync_is_tone_zero_at_its_16_places_and_data_is_tones_1_to_8` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt9.rs` -> `[@ANCHOR: ham_digital_modes:jt9_channel_tones]`)*
- `encode_message` (jt9.rs): The 85 tones of a message text.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt9.rs` -> `[@ANCHOR: ham_digital_modes:jt9_encode_message]`)*
- `fast_samples_per_symbol` (jt9.rs): Samples per symbol at 12 kHz of the fast sub-modes E to H: 480, 240, 120, 60.
  Verified by `fast_submodes_halve_the_symbol_from_e_to_h` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt9.rs` -> `[@ANCHOR: ham_digital_modes:jt9_fast_samples_per_symbol]`)*
- `waveform` (jt9.rs): The audio of the tones: constant-amplitude phase-continuous tones at f0 + tone * 12000 / nsps.
  Verified by `the_audio_is_85_symbols_long_and_the_tones_sit_at_whole_baud_steps` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt9.rs` -> `[@ANCHOR: ham_digital_modes:jt9_waveform]`)*
