# FT4 transmit functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `scramble` (ft4.rs): XOR the scrambling sequence onto message bits (its own inverse).
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ft4_encode.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_scramble]`)*
- `tones_from_bits` (ft4.rs): The 103 FT4 channel tones for 77 message bits.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ft4_encode.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_tones_from_bits]`)*
- `tones` (ft4.rs): The 103 FT4 channel tones for message text, or `None` if it cannot be packed.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/ft4_encode.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_tones]`)*
- `pulse` (ft4.rs): pulse
  Verified by `audio_has_the_ft4_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/ft4_encode.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_pulse]`)*
- `modulate` (ft4.rs): Continuous-phase Gaussian FSK audio for 103 tones: tone `k` at `f0 + 20.833 k` Hz, unit amplitude, 105 symbol times long (one silent-deviation slot before and after the tones, with a raised-cosine ramp over each).
  Verified by `audio_has_the_ft4_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/ft4_encode.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_modulate]`)*
- `synthesize` (ft4.rs): Audio (12 kHz mono) for message text with tone 0 at `f0` Hz.
  Verified by `audio_has_the_ft4_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/ft4_encode.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_synthesize]`)*
