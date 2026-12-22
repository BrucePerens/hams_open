# JT4 encoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `channel_tones` (jt4.rs): The 206 tones for 12 message symbols: twice the interleaved code bit plus the sync bit (inverted when asked).
  Verified by `the_high_bit_of_a_tone_is_the_code_bit_and_the_low_bit_the_sync_bit` in `daemons/ham_digital_modes/tests/integration/jt4_encode.rs`.
  *(Reference: `src/jt4.rs` -> `[@ANCHOR: ham_digital_modes:jt4_channel_tones]`)*
- `encode_message` (jt4.rs): The 206 tones of a message text; the sync is inverted when the message has a `-` at position 9 or later followed by 0, 1, 2 or 3.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt4_encode.rs`.
  *(Reference: `src/jt4.rs` -> `[@ANCHOR: ham_digital_modes:jt4_encode_message]`)*
- `waveform` (jt4.rs): The audio of the tones: constant-amplitude phase-continuous tones at f0 + tone * 4.375 * m, 12000/4.375 samples per symbol.
  Verified by `the_audio_is_206_symbols_long_and_sub_modes_scale_the_spacing` in `daemons/ham_digital_modes/tests/integration/jt4_encode.rs`.
  *(Reference: `src/jt4.rs` -> `[@ANCHOR: ham_digital_modes:jt4_waveform]`)*
