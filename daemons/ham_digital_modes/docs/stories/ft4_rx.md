# FT4 receive (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `decode` (ft4_rx.rs): Decode every FT4 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz, with no hashed calls known beforehand.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/integration/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_decode]`)*
- `decode_with` (ft4_rx.rs): Like `decode`, resolving hashed calls through `hashes` and adding every call the slot reveals.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/integration/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_decode_with]`)*
- `modulate_at` (ft4.rs): `modulate` at another sample rate, a whole multiple of 12 kHz.
  Verified by `ft4_modulate_at_12k_is_modulate` in `daemons/ham_digital_modes/tests/integration/ft4_live.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_modulate_at]`)*
- `synthesize_at` (ft4.rs): Audio at a whole multiple of 12 kHz for message text with tone 0 at `f0` Hz.
  Verified by `ft4_48k_round_trip_through_streaming_decoder` in `daemons/ham_digital_modes/tests/integration/ft4_live.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_synthesize_at]`)*
- `baseband` (ft4.rs): The FT4 signal as complex baseband (tone 0 at 0 Hz), starting one symbol time before symbol 0; used to subtract a decoded signal from a slot.
  Verified by `ft4_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_baseband]`)*
- `phases` (ft4.rs): Phase at each sample of the FT4 signal: carrier step plus the Gaussian-smoothed tone deviation.
  Verified by `ft4_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_phases]`)*
- `ramp` (ft4.rs): Raised-cosine ramp over the first and last symbol time.
  Verified by `ft4_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/ft4.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_ramp]`)*
