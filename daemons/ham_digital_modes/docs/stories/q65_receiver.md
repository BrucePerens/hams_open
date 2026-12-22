# Q65 receiver functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `symbol_powers` (rx.rs): Powers of the 65 tones in each of the 85 symbols for a transmission at a given start sample and tone-0 frequency; the squared magnitude of the one-symbol rectangular-window DFT at each tone's exact frequency.
  Verified by `the_loudest_tone_of_each_symbol_is_the_one_sent` in `daemons/ham_digital_modes/tests/integration/q65_rx.rs`.
  *(Reference: `src/q65/rx.rs` -> `[@ANCHOR: ham_digital_modes:q65_symbol_powers]`)*
- `sync_strength` (rx.rs): Mean tone-0 power at the 22 sync symbols over the mean at the 63 data symbols, minus one.
  Verified by `sync_strength_is_high_for_the_sync_pattern_and_near_zero_for_flat_power` in `daemons/ham_digital_modes/tests/integration/q65_rx.rs`.
  *(Reference: `src/q65/rx.rs` -> `[@ANCHOR: ham_digital_modes:q65_sync_strength]`)*
- `find_candidates` (rx.rs): Search the audio for transmissions: a coarse quarter-symbol / half-baud spectrogram scan scored with `sync_strength`, the best local maxima refined on a finer grid by direct DFT; strongest first.
  Verified by `the_search_finds_a_signal_off_the_nominal_time_and_frequency_in_noise` in `daemons/ham_digital_modes/tests/integration/q65_rx.rs`.
  *(Reference: `src/q65/rx.rs` -> `[@ANCHOR: ham_digital_modes:q65_find_candidates]`)*
