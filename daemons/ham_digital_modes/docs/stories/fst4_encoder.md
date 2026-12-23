# FST4 and FST4W transmit functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `symbol_samples` (mod.rs): Samples per symbol at 12 kHz for a T/R period in seconds (15, 30, 60, 120, 300, 900 or 1800), else `None`.
  Verified by `symbol_lengths_by_period` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_symbol_samples]`)*
- `tones_from_codeword` (mod.rs): The 160 channel tones for a 240-bit code word: sync words and 120 Gray-coded data symbols in the frame layout.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_tones_from_codeword]`)*
- `tones_from_bits` (mod.rs): The 160 FST4 channel tones for 77 message bits.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_tones_from_bits]`)*
- `tones` (mod.rs): The 160 FST4 channel tones for message text (any FT8-style 77-bit message), or `None` if it cannot be packed.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_tones]`)*
- `pack_wspr` (mod.rs): The 50 bits of an FST4W message `CALL GRID DBM` (a standard call, a four-character grid, a power WSPR can send: 0, 3, 7, 10, ... 60 dBm), or `None`.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_pack_wspr]`)*
- `unpack_wspr` (mod.rs): The text of 50 FST4W message bits (`CALL GRID DBM`), or `None` if they are not a type 1 message.
  Verified by `wspr_messages_round_trip_and_bad_ones_are_refused` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_unpack_wspr]`)*
- `tones_wspr_from_bits` (mod.rs): The 160 FST4W channel tones for 50 message bits.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_tones_wspr_from_bits]`)*
- `tones_wspr` (mod.rs): The 160 FST4W channel tones for `CALL GRID DBM`, or `None` if it cannot be packed.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_tones_wspr]`)*
- `pulse` (mod.rs): Gaussian frequency pulse of bandwidth-time product 2: the response to one symbol, `t` in symbol periods from its centre.
  Verified by `audio_matches_wsjtx_simulator` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_pulse]`)*
- `modulate` (mod.rs): Audio of the 160 tones as continuous-phase Gaussian FSK at 12 kHz, unit amplitude: tone `k` at `f0 + k x 12000 / nsps` Hz (`nsps` samples per symbol), `160 nsps` samples long, with a raised-cosine ramp over the first and last quarter symbol.
  Verified by `audio_matches_wsjtx_simulator` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_modulate]`)*
- `transmission` (mod.rs): A whole T/R period of audio (`period_s` x 12000 samples) with the transmission starting 1.0 s in (0.5 s for 15 s), tone 0 at `f0` Hz; `None` for a period FST4 does not have.
  Verified by `transmission_fills_the_period_and_starts_after_the_lead_in` in `daemons/ham_digital_modes/tests/integration/fst4_encode.rs`.
  *(Reference: `src/fst4/mod.rs` -> `[@ANCHOR: ham_digital_modes:fst4_transmission]`)*
