# JT4 decoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `Jt4Decoded` (jt4_rx.rs): One decoded transmission. Fields: `text` the message, `frequency_hz` tone 0, `start_s` the start of the first symbol, `inverted_sync` whether the sync bits were inverted, `cycles` the sequential decoder's cycles.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_decoded]`)*
- `decode_audio` (jt4_rx.rs): Decode every JT4 transmission found in the audio whose tone 0 lies in the band and starts within the allowed time; sync search on the low tone bit, soft bits from the two tones each data bit chooses between, sequential decoding.
  Verified by `decodes_in_noise_at_minus_15_to_minus_22_db` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_decode_audio]`)*
