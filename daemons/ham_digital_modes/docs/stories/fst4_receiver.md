# FST4 and FST4W receiver functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `record_spectrum` (rx.rs): The record's spectrum: `audio` (zero padded or cut) of `nfft` samples through a forward FFT.
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_record_spectrum]`)*
- `candidates` (rx.rs): Frequencies (of tone 0) in `f_lo..=f_hi` worth trying, best first: the sum of the spectrum's power in four windows one baud wide at the four tone positions, on a grid a quarter baud apart, compared with the median over the band; local maxima only.
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_candidates]`)*
- `downsample` (rx.rs): Baseband around `fc` Hz: the part of the record's spectrum within half of 12000 / `ndown` Hz of `fc`, shifted to zero and transformed back, so one sample in `ndown` of the record's time at complex baseband (an analytic signal), with a raised-cosine taper over the outer tenth of the band.
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_downsample]`)*
- `sync_references` (rx.rs): The complex baseband of the two sync words at `nss` samples per symbol (centre of the four tones at 0 Hz, tone `t` at `t - 1.5` baud), each 8 `nss` samples long, phase continuous.
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_sync_references]`)*
- `sync_search` (rx.rs): Search start sample and frequency offset for the best sync score: coarse in time (a quarter symbol) and frequency (1/16 baud over +-1/2 baud), then fine (a sample, 1/64 baud).
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_sync_search]`)*
- `symbol_correlations` (rx.rs): Correlation of each of the 160 symbols with each of the four tones, for a signal at `sync`: the baseband is rotated to remove the offset, each symbol is integrated against the four tones, and the result is multiplied by `(-1)^symbol` (the carrier advances half a cycle in every symbol, whichever tone is sent) so that neighbouring symbols add coherently.
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_symbol_correlations]`)*
- `bit_metrics` (rx.rs): Soft bits for all 320 bits of the frame from groups of `nsym` (1, 2, 4 or 8) symbols (groups start at multiples of `nsym`): for each bit, the largest coherent correlation magnitude over all tone sequences of the group that have the bit at 1 minus the largest over those that have it at 0. Positive means 1. Divided by their rms (not the spread about the mean, as in WSJT-X).
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_bit_metrics]`)*
- `data_llrs` (rx.rs): The 240 code word LLRs from the 320 frame bit metrics: the data symbols' bits, scaled.
  Verified by `decodes_a_clean_signal_in_every_period_up_to_120_seconds` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_data_llrs]`)*
- `decode` (rx.rs): Decode every FST4 (or FST4W) transmission with tone 0 between `f_lo` and `f_hi` Hz in one T/R period of 12 kHz audio (`period_s` seconds; shorter audio is padded with silence). Strongest candidates first, at most 20 tried; each is tried with soft bits from groups of 1, 2, 4 and 8 symbols in turn. Empty for a period FST4 does not have.
  Verified by `our_receiver_reads_fst4sim_signals` in `daemons/ham_digital_modes/tests/integration/fst4_oracle.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_decode]`)*
- `tone_snr` (rx.rs): Signal to noise ratio in a bandwidth of one baud from the correlations and the tones that were sent: mean power at the sent tone minus the mean at the three others (noise only), over the latter; at least 1e-3.
  Verified by `decodes_in_noise_and_reports_the_signal_to_noise_ratio` in `daemons/ham_digital_modes/tests/integration/fst4_rx.rs`.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_tone_snr]`)*

## Internal helpers

- `decimation` (rx.rs): Gives the factor from 12 kHz down to the narrow baseband for a transmit period in seconds, leaving 36 to 42 samples a symbol; nothing for an unknown period.
  Verified by `decimation_leaves_36_to_42_samples_a_symbol` in the module's tests.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_decimation]`)*
- `lead_seconds` (rx.rs): Gives the nominal delay from the start of a period to the start of the transmission: 0.5 s for the 15 s period, 1 s for the others.
  Verified by `lead_seconds_is_shorter_for_the_15_second_period` in the module's tests.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_lead_seconds]`)*
- `sync_score` (rx.rs): Takes the baseband, a start index, the samples per symbol and the two rotated sync references, and returns the sum of the five coherent correlation magnitudes; the baseband must hold the whole transmission from the start.
  Verified by `sync_score_sums_the_five_sync_word_correlations` in the module's tests.
  *(Reference: `src/fst4/rx.rs` -> `[@ANCHOR: ham_digital_modes:fst4_sync_score]`)*
