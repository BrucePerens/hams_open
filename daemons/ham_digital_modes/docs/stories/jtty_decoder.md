# JTTY decoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `tone_power` (decode.rs): Power of the 384-sample DFT at `freq` over `x[start..start+NSPS]` (zero outside the buffer).
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_tone_power]`)*
- `symbol_powers` (decode.rs): The four tone powers of symbol `sym` of a frame starting at `start` with tone 0 at `f0`.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_symbol_powers]`)*
- `sync_quality` (decode.rs): Sync quality of a frame hypothesis: sync-tone power over total power across the 13 symbols.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_sync_quality]`)*
- `tone_for` (decode.rs): Tone emitted when the register is `reg` (10 bits, newest input in bit 0).
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_tone_for]`)*
- `tbcc_decode` (decode.rs): Soft tail-biting decode (wrap-around Viterbi, two laps) of the 46 data symbols; returns the information words (46 bits) of the best end states, best first.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_tbcc_decode]`)*
- `decode_frame_at` (decode.rs): Try to decode one frame at a known `start` sample and tone-0 frequency `f0`.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_decode_frame_at]`)*
- `coarse_candidates` (decode.rs): Coarse search: quarter-symbol steps in time, half-tone steps in frequency.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_coarse_candidates]`)*
- `refine` (decode.rs): Refine a candidate in time and frequency by sync quality.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_refine]`)*
- `decode_frames` (decode.rs): Decode every JTTY frame in `x` (12 kHz mono) whose tone 0 lies in `f_lo..=f_hi` Hz.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_decode_frames]`)*
- `group_messages` (decode.rs): Group decoded frames into transmissions: same frequency (within 4 Hz), frames one frame time apart, split after an end-of-message frame.
  Verified by `multi_frame_message_is_joined` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_group_messages]`)*
- `decode` (decode.rs): Decode all transmissions in `x`: frames grouped into messages.
  Verified by `clean_signal_decodes_at_any_offset` in `daemons/ham_digital_modes/tests/integration/jtty_decode.rs`.
  *(Reference: `src/jtty/decode.rs` -> `[@ANCHOR: ham_digital_modes:jtty_decode]`)*
