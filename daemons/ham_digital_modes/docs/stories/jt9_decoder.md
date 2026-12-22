# JT9 decoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `deinterleave_llr` (jt_code.rs): Put per-bit values received in transmission order back into encoder order.
  Verified by `deinterleaving_soft_values_undoes_the_interleaver` in `daemons/ham_digital_modes/tests/integration/jt9_decode.rs`.
  *(Reference: `src/jt_code.rs` -> `[@ANCHOR: ham_digital_modes:jt_code_deinterleave_llr]`)*
- `Jt9Decoded` (jt9_rx.rs): One decoded transmission. Fields: `text` the message, `frequency_hz` the sync tone, `start_s` the start of the first symbol, `sync_ratio` the sync strength (sync-tone energy over data-time energy at that frequency), `cycles` the sequential decoder's cycles.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt9_decode.rs`.
  *(Reference: `src/jt9_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt9_decoded]`)*
- `decode_audio` (jt9_rx.rs): Decode every JT9 transmission found in the audio whose sync tone lies in the band and starts within the allowed time; sync search, nine-tone energies as soft bits, sequential decoding.
  Verified by `decodes_in_noise_at_minus_20_and_minus_24_db` in `daemons/ham_digital_modes/tests/integration/jt9_decode.rs`.
  *(Reference: `src/jt9_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt9_decode_audio]`)*
