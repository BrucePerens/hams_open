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
- `decode_symbols` (decode.rs): Belief propagation on the QRA(15,65) graph over GF(64) from 63 symbol likelihoods; returns the 13 message symbols when the most likely symbols form a code word with a matching CRC.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_symbols]`)*
- `symbols_to_bits` (decode.rs): The 77 message bits for 13 message symbols (inverse of `message_symbols`, RR73 for a 32373 grid).
  Verified by `the_bits_come_back_from_the_symbols` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_symbols_to_bits]`)*
- `symbol_likelihoods` (decode.rs): Rician likelihoods of the 64 tones in each of the 63 data symbols, signal and noise power estimated from the powers themselves.
  Verified by `likelihoods_favour_the_tone_that_was_sent_and_need_85_symbols_and_a_signal` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_symbol_likelihoods]`)*
- `decode_audio` (decode.rs): Decode every transmission in one period of audio: sync search, tone powers, likelihoods, belief propagation; each message once, strongest first.
  Verified by `a_clean_transmission_round_trips` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_audio]`)*
- `log_table` (decode.rs): The discrete log table of GF(64), built at compile time from the exp table.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_log_table]`)*
- `gf_mul` (decode.rs): Product in GF(64) by the log and exp tables.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_gf_mul]`)*
- `wht` (decode.rs): In-place Walsh-Hadamard transform of a 64-value distribution.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_wht]`)*
- `xor_conv` (decode.rs): Distribution of the xor of two independent symbols (their probabilities convolved over xor, by Walsh-Hadamard transforms).
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_xor_conv]`)*
- `normalise` (decode.rs): A distribution floored just above zero and scaled to sum to one.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_normalise]`)*
- `times` (decode.rs): The pointwise product of two distributions, normalised.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_times]`)*
- `scaled` (decode.rs): The distribution of `w * x` for a distribution of `x`.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_scaled]`)*
- `argmax` (decode.rs): The most likely symbol value of a distribution.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_argmax]`)*
- `log_i0` (decode.rs): ln of the modified Bessel function I0.
  Verified by `likelihoods_favour_the_tone_that_was_sent_and_need_85_symbols_and_a_signal` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_log_i0]`)*
- `tones_present` (decode.rs): Whether the decoded code word's tones really are in the audio: their mean power must be at least 1.5 times the mean over all tones; refuses flat evidence.
  Verified by `plain_noise_decodes_to_nothing` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_tones_present]`)*
- `tone0_powers` (rx.rs): Tone-0 power in each of the 85 symbols for one hypothesis (the direct DFT, no other tones).
  Verified by `the_search_finds_a_signal_off_the_nominal_time_and_frequency_in_noise` in `daemons/ham_digital_modes/tests/integration/q65_rx.rs`.
  *(Reference: `src/q65/rx.rs` -> `[@ANCHOR: ham_digital_modes:q65_tone0_powers]`)*
- `bin_energies` (rx.rs): The energies the fast-fading metric reads, for a transmission at a given start sample and tone-0 frequency: for each of the 63 data symbols, 64 x (2 + m) bins one baud apart (m = the sub-mode's tone spacing in bauds), data tone 0 centred on bin 64, each the squared magnitude of the one-symbol rectangular-window DFT at that bin's frequency, made with one FFT per symbol. Returns None for a period or sub-mode that does not exist.
  Verified by `decodes_symbol_by_symbol_fading_signal` in `daemons/ham_digital_modes/tests/integration/q65_fading.rs`.
  *(Reference: `src/q65/rx.rs` -> `[@ANCHOR: ham_digital_modes:q65_bin_energies]`)*
- `symbol_likelihoods_fading` (decode.rs): Likelihoods of the 64 tones in each of the 63 data symbols under fast fading, from the bin energies of `bin_energies`: each tone's log-likelihood is the weighted sum of the energies of the bins around its centre, with weights from the Gaussian or Lorentzian tap tables for the given spread bandwidth times symbol time and the tuned Es/No raised for the spread; the noise level comes from the mean of all energies. Returns None for a wrong length, an unknown sub-mode or a non-positive spread.
  Verified by `fast_fading_metric_matches_wsjtx` in `daemons/ham_digital_modes/tests/integration/q65_fading.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_symbol_likelihoods_fading]`)*
- `decode_audio_fading` (decode.rs): Decode every transmission in one period of audio that has Doppler spread (EME, aurora, ionospheric paths): the same search, belief propagation and checks as `decode_audio` but with the fast-fading likelihoods for a given spread bandwidth times symbol time and fading shape; each message once, strongest first.
  Verified by `decodes_symbol_by_symbol_fading_signal` in `daemons/ham_digital_modes/tests/integration/q65_fading.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_audio_fading]`)*
- `decode_with` (decode.rs): The search shared by `decode_audio` and `decode_audio_fading`: candidates from the sync search, then the likelihoods the caller supplies, belief propagation, the tones-present check and the removal of repeated messages, in the order of strongest sync first.
  Verified by `decodes_symbol_by_symbol_fading_signal` in `daemons/ham_digital_modes/tests/integration/q65_fading.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_with]`)*
- `ap_masks` (ap.rs): The a priori masks that apply to an operator's context, as (type, mask) pairs: CQ (type 1), own call (2), own and his call (3), and own and his call with RRR, 73 or RR73 (4 to 6). Each mask marks which of the 78 payload bits are known and their values, taken by packing the same messages with `pack77`; types 2 to 6 need standard calls, 3 to 6 his call, pileup mode leaves bit 78 free in type 3, and CQ-only asks for type 1 alone.
  Verified by `masks_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/q65_ap.rs`.
  *(Reference: `src/q65/ap.rs` -> `[@ANCHOR: ham_digital_modes:q65_ap_masks]`)*
- `apply_ap` (ap.rs): The likelihoods of the 63 channel symbols with every value that contradicts a known bit set to zero; message symbol s holds payload bits 6s to 6s+5 and the check symbols are not changed. Used by the a priori decode to force the decoder toward messages that start with the known calls.
  Verified by `a_mask_zeroes_only_the_values_it_forbids` in `daemons/ham_digital_modes/tests/integration/q65_ap.rs`.
  *(Reference: `src/q65/ap.rs` -> `[@ANCHOR: ham_digital_modes:q65_apply_ap]`)*
- `decode_audio_ap` (decode.rs): `decode_audio` with a priori decoding: a candidate the plain decode cannot read is tried again with each mask of `ap_masks`, and a result is accepted only if its tones are really in the audio. Reaches about 2 dB below the plain decoder when the message is a reply between known calls.
  Verified by `ap_decodes_signals_the_plain_decoder_misses` in `daemons/ham_digital_modes/tests/integration/q65_ap.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_audio_ap]`)*
- `message_symbols_copied` (mod.rs): The 13 message symbols with the spare 78th bit (the low bit of the last symbol, normally zero) set to the given value; the Pileup "copied last transmission" indication. `message_symbols` is this with the bit clear, so the other twelve symbols and the grid rewrite are the same.
  Verified by `the_copied_bit_is_the_low_bit_of_the_last_symbol_and_changes_only_that_symbol_and_the_checks` in `daemons/ham_digital_modes/tests/integration/q65_average.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_message_symbols_copied]`)*
- `channel_tones_copied` (mod.rs): The 85 tones of a transmission sent with the Pileup copied bit set as given; `channel_tones` is this with the bit clear. The bit changes the last message symbol, the CRC and the check symbols.
  Verified by `the_copied_bit_is_the_low_bit_of_the_last_symbol_and_changes_only_that_symbol_and_the_checks` in `daemons/ham_digital_modes/tests/integration/q65_average.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:q65_channel_tones_copied]`)*
- `decode_symbols_spare` (decode.rs): `decode_symbols` that, when told the spare bit is free, accepts a last message symbol with its low bit set instead of treating that as a prior and a failure; used for Pileup, where the bit carries the copied indication.
  Verified by `pileup_decoding_reports_the_copied_bit_and_plain_decoding_refuses_it` in `daemons/ham_digital_modes/tests/integration/q65_average.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_symbols_spare]`)*
- `symbol_likelihoods_periods` (decode.rs): Likelihoods of the 64 tones in each of the 63 data symbols from several periods of the same transmission: signal and noise power estimated from the powers pooled over the periods, and each tone's likelihood the product over the periods of its Rician likelihood.
  Verified by `averaging_four_periods_reads_what_one_cannot` in `daemons/ham_digital_modes/tests/integration/q65_average.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_symbol_likelihoods_periods]`)*
- `decode_periods` (decode.rs): Decode Q65 from one or more periods of a repeated transmission: candidates from every period (the same place counts once), tone powers averaged for ranking, per-period likelihoods multiplied, belief propagation, optional a priori masks and the Pileup bit reported in `Decoded::copied`; each message once, strongest first.
  Verified by `averaging_four_periods_reads_what_one_cannot` in `daemons/ham_digital_modes/tests/integration/q65_average.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:q65_decode_periods]`)*

## Internal helpers

- `mask_of` (ap.rs): Takes half-open bit ranges and a 78-bit payload and returns the a-priori mask that knows exactly those bits, with their values.
  Verified by `mask_of_knows_only_the_bits_in_the_ranges` in the module's tests.
  *(Reference: `src/q65/ap.rs` -> `[@ANCHOR: ham_digital_modes:q65_ap_mask_of]`)*
