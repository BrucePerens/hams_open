# JT4 decoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `Jt4Decoded` (jt4_rx.rs): One decoded transmission. Fields: `text` the message, `frequency_hz` tone 0, `start_s` the start of the first symbol, `inverted_sync` whether the sync bits were inverted, `cycles` the sequential decoder's cycles.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_decoded]`)*
- `decode_audio` (jt4_rx.rs): Decode every JT4 transmission found in the audio whose tone 0 lies in the band and starts within the allowed time; sync search on the low tone bit, soft bits from the two tones each data bit chooses between, sequential decoding.
  Verified by `decodes_in_noise_at_minus_15_to_minus_22_db` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_decode_audio]`)*
- `tone_energy` (jt4_rx.rs): Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_tone_energy]`)*
- `symbol_energies` (jt4_rx.rs): The four tone energies of symbol `i` for a frame starting at sample `t0` with tone 0 at `f0`.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_symbol_energies]`)*
- `sync_score` (jt4_rx.rs): How well the sync bits fit: energy in the tones whose low bit matches the sync vector minus the energy in the others, over the total; negative for the inverted sync.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_sync_score]`)*
- `find_candidates` (jt4_rx.rs): Candidate frames: (|sync score|, first-symbol sample, tone 0 Hz), strongest first, one per 8 Hz.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:jt4_find_candidates]`)*
