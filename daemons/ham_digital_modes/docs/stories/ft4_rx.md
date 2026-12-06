# FT4 receive (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `decode` (ft4_rx.rs): Decode every FT4 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz, with no hashed calls known beforehand.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_decode]`)*
- `decode_with` (ft4_rx.rs): Like `decode`, resolving hashed calls through `hashes` and adding every call the slot reveals.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_decode_with]`)*
