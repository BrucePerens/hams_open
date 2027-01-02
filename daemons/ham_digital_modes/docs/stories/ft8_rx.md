# FT8/FT4 receive engine and FT8 receive (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `df` (rx.rs): df
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_df]`)*
- `hop` (rx.rs): hop
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_hop]`)*
- `bin` (rx.rs): bin
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_bin]`)*
- `bits` (rx.rs): bits
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_bits]`)*
- `is_sync` (rx.rs): is_sync
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_is_sync]`)*
- `tone_amp` (rx.rs): Complex amplitude of tone frequency `f` over `nsps` samples starting at `start`.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_tone_amp]`)*
- `spectrogram` (rx.rs): Power spectrogram: `p[bin][frame]` is the power of frequency `f_lo + bin*bin_spacing` over the `nsps` samples starting at `frame*hop`.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_spectrogram]`)*
- `grid_sync` (rx.rs): Sync score of a candidate on the spectrogram: sync-tone power over all-tone power.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_grid_sync]`)*
- `amp_sync` (rx.rs): Sync power fraction and mean signal / noise tone power, from exact amplitudes of the sync symbols only.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_amp_sync]`)*
- `llr` (rx.rs): Log-likelihood ratios (positive = bit 1) from tone amplitudes: for each bit of a data symbol, the strongest tone consistent with 1 minus the strongest consistent with 0, normalised to unit RMS and scaled.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_llr]`)*
- `decode` (rx.rs): Decode every signal of mode `m` found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz. `finish` turns the 77 decoded bits into message text (FT4 unscrambles first).
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_decode]`)*
- `decode` (ft8_rx.rs): Decode every FT8 signal found in 12 kHz audio (one slot) with tone 0 between `f_lo` and `f_hi` Hz, with no hashed calls known beforehand.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/ft8_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft8_decode]`)*
- `decode_with` (ft8_rx.rs): Like `decode`, resolving hashed calls through `hashes` and adding every call the slot reveals to it, so later slots resolve them too.
  Verified by `several_signals_in_one_slot` in `daemons/ham_digital_modes/tests/integration/ft8_decode.rs`.
  *(Reference: `src/ftx/ft8_rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft8_decode_with]`)*
- `decode_pass` (rx.rs): One search of the audio for signals the earlier passes did not find; the engine runs up to three, each on the audio with the signals found so far subtracted.
  Verified by `ft8_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_decode_pass]`)*
- `hard_errors` (rx.rs): How many of a decoded message's 174 codeword bits the received values contradict; an ordered-statistics result with more than 36 is refused, so a signal of another mode or one cut off by the slot is not reported as a message.
  Verified by `an_ft8_signal_in_the_slot_decodes_as_no_ft4_message` in `daemons/ham_digital_modes/tests/integration/ft4_decode.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_hard_errors]`)*
- `subtract` (rx.rs): Remove a decoded signal from the audio: rebuild its waveform, refine its time and frequency, fit its complex gain in windows, and subtract.
  Verified by `ft8_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_subtract]`)*
- `synthesize_baseband` (ft8.rs): The FT8 signal as complex baseband (tone 0 at 0 Hz), the modulation of `synthesize_waveform` without its carrier.
  Verified by `ft8_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ft8.rs` -> `[@ANCHOR: ham_digital_modes:ft8_synthesize_baseband]`)*
- `ft8_tones_from_bits` (mod.rs): The 79 FT8 channel tones for 77 message bits.
  Verified by `ft8_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/mod.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft8_tones_from_bits]`)*
- `polar_with_pulse` (ft8.rs): Per sample amplitude and modulation phase (without the carrier) of the FT8 GFSK signal.
  Verified by `ft8_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ft8.rs` -> `[@ANCHOR: ham_digital_modes:ft8_polar_with_pulse]`)*
- `window_corr` (rx.rs): Correlation of the audio with a decoded signal's baseband, in windows, with each window's energy and centre.
  Verified by `ft8_weak_signal_beside_a_strong_one_is_found` in `daemons/ham_digital_modes/tests/integration/ftx_subtract.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_window_corr]`)*
- `amps_complex` (rx.rs): Complex tone amplitudes of each channel symbol, all referred to one carrier phase so neighbouring symbols can be added coherently.
  Verified by `ft8_threshold_signals_decode` in `daemons/ham_digital_modes/tests/integration/ftx_coherent.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_amps_complex]`)*
- `refine_freq` (rx.rs): Tone-0 frequency refined on the Costas symbols summed coherently over each sync word.
  Verified by `ft8_threshold_signals_decode` in `daemons/ham_digital_modes/tests/integration/ftx_coherent.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_refine_freq]`)*
- `llr_coherent` (rx.rs): Log-likelihood ratios from groups of 2 or 3 neighbouring data symbols judged together by the coherent sum of their complex amplitudes.
  Verified by `ft8_threshold_signals_decode` in `daemons/ham_digital_modes/tests/integration/ftx_coherent.rs`.
  *(Reference: `src/ftx/rx.rs` -> `[@ANCHOR: ham_digital_modes:ftx_rx_llr_coherent]`)*
