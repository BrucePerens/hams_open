# Q65 encoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `message_symbols` (mod.rs): The 77 message bits as the 13 six-bit symbols the code carries (twelve of six bits, then the last five bits doubled); a grid field of 32373 is sent as 32403 (RR73).
  Verified by `the_77_bits_become_twelve_six_bit_symbols_and_a_last_one_doubled` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_message_symbols]`)*
- `crc12` (mod.rs): The 12-bit CRC of the 13 message symbols as two six-bit symbols.
  Verified by `the_code_words_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_crc12]`)*
- `encode` (mod.rs): The 63 channel symbols for 13 message symbols: the message symbols, then 50 check symbols from the accumulator code over the 15 information symbols.
  Verified by `the_code_words_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_encode]`)*
- `channel_tones` (mod.rs): The 85 tones of a transmission: tone 0 at the 22 sync positions, tone symbol+1 for each code symbol.
  Verified by `sync_is_tone_zero_at_its_22_places_and_data_is_tones_1_to_64` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_channel_tones]`)*
- `submode_multiplier` (mod.rs): The sub-mode letter A to E as a tone-spacing multiplier (1, 2, 4, 8, 16).
  Verified by `the_audio_is_85_symbols_long_and_a_wrong_period_or_submode_is_refused` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_submode_multiplier]`)*
- `samples_per_symbol` (mod.rs): Samples per symbol at 12 000 Hz for a sequence length of 15, 30, 60, 120 or 300 seconds.
  Verified by `the_audio_is_85_symbols_long_and_a_wrong_period_or_submode_is_refused` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_samples_per_symbol]`)*
- `waveform` (mod.rs): The audio of the 85 tones: constant-amplitude tones at f0 + tone * baud * multiplier, phase continuous.
  Verified by `the_tones_sit_where_the_submode_spacing_puts_them` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_waveform]`)*
- `field_powers` (mod.rs): Powers of the generator of GF(64) (primitive polynomial x^6 + x + 1), built at compile time into the exp table.
  Verified by `the_code_words_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_field_powers]`)*

## Expected messages (multiple callers)

`decode_periods_list` [@ANCHOR: ham_digital_modes:q65_decode_periods_list] also compares a candidate that will not decode
with a list of messages the caller expects, scored by [@ANCHOR: ham_digital_modes:q65_best_listed]. Only listed messages
can come out that way. On the simulated test signal at -23 dB it read 16 of 20 where the plain decoder read none. Not wired into
the relay.
