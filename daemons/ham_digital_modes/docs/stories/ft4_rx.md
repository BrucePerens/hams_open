# FT4 receive functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `tone_amp` (ft4_rx.rs): Complex amplitude of tone frequency `f` over the 576 samples starting at `start`.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_tone_amp]`)*
- `spectrogram` (ft4_rx.rs): Power spectrogram: `p[bin][frame]` is the power of frequency `f_lo + bin*BIN` over the 576 samples starting at `frame*HOP`.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_spectrogram]`)*
- `grid_sync` (ft4_rx.rs): Sync score of a candidate on the spectrogram: sync-tone power over all-tone power.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_grid_sync]`)*
- `amps` (ft4_rx.rs): The 4 tone amplitudes of each of the 103 symbols for a candidate start (samples) and tone-0 frequency.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_amps]`)*
- `amp_sync` (ft4_rx.rs): Sync score from exact amplitudes of the 16 sync symbols only.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_amp_sync]`)*
- `llr` (ft4_rx.rs): 174 log-likelihood ratios (positive = bit 1) from tone amplitudes: for each of the two bits of a data symbol, the strongest tone consistent with 1 minus the strongest consistent with 0.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_llr]`)*
- `try_decode` (ft4_rx.rs): Decode one candidate to message text.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_rx_try_decode]`)*
- `decode` (ft4_rx.rs): Decode every FT4 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz.
  Verified by `decodes_clean_and_offset` in `daemons/ham_digital_modes/tests/ft4_decode.rs`.
  *(Reference: `src/ftx/ft4_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft4_decode]`)*
