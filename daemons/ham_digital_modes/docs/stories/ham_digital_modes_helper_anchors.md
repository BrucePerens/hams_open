# ham_digital_modes helper functions

Each entry restates what the function does and names the test that reaches it and asserts on the result (anchors ADR 0090, entries ADR 0113). These are the internal helpers behind the public decoder and encoder functions documented in the sibling stories.

- `bit_metric` (`src/fano.rs`): Metric of a code bit `c` given the log odds `llr` (positive: a 1 is more likely), as log2(P(c | received) / P(c)) minus the rate: 0.5 + log2 of the probability the received value gives to `c`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `noiseless_bits_decode_in_one_pass` in `daemons/ham_digital_modes/tests/integration/fano_decode.rs`.
  *(Reference: `src/fano.rs` -> `[@ANCHOR: ham_digital_modes:dm_fano_bit_metric]`)*
- `leaders` (`src/golay.rs`): Error patterns (23 bits, at most 3 set) by syndrome; the code is perfect, so every syndrome has exactly one. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `every_pattern_of_up_to_three_errors_is_corrected` in `daemons/ham_digital_modes/src/golay.rs`.
  *(Reference: `src/golay.rs` -> `[@ANCHOR: ham_digital_modes:dm_golay_leaders]`)*
- `remainder` (`src/golay.rs`): The remainder of a 23-bit value on division by the generator (an 11-bit syndrome). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `every_pattern_of_up_to_three_errors_is_corrected` in `daemons/ham_digital_modes/src/golay.rs`.
  *(Reference: `src/golay.rs` -> `[@ANCHOR: ham_digital_modes:dm_golay_remainder]`)*
- `find_candidates` (`src/jt4_rx.rs`): Candidate frames: (|sync score|, first-symbol sample, tone 0 Hz), strongest first, one per 8 Hz. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt4_rx_find_candidates]`)*
- `symbol_energies` (`src/jt4_rx.rs`): The four tone energies of symbol `i` for a frame starting at sample `t0` with tone 0 at `f0`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt4_rx_symbol_energies]`)*
- `sync_score` (`src/jt4_rx.rs`): How well the sync bits fit: the energy in the tones whose low bit matches the sync vector minus the energy in the others, over the total; positive for the normal sync, negative for the inverted one. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt4_rx_sync_score]`)*
- `tone_energy` (`src/jt4_rx.rs`): Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt4_decode.rs`.
  *(Reference: `src/jt4_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt4_rx_tone_energy]`)*
- `berlekamp_massey` (`src/jt65/decode.rs`): Berlekamp-Massey: the shortest connection polynomial (lowest power first) that generates the sequence. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_berlekamp_massey]`)*
- `call_char` (`src/jt65/decode.rs`): Internal helper `call_char` of `src/jt65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_call_char]`)*
- `find_candidates` (`src/jt65/decode.rs`): Frame offsets and frequencies of candidate transmissions: (sync strength, first-symbol sample, sync tone Hz, flag). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_find_candidates]`)*
- `gf_div` (`src/jt65/decode.rs`): Internal helper `gf_div` of `src/jt65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_gf_div]`)*
- `poly_mul` (`src/jt65/decode.rs`): Internal helper `poly_mul` of `src/jt65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_poly_mul]`)*
- `syndromes` (`src/jt65/decode.rs`): Internal helper `syndromes` of `src/jt65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_syndromes]`)*
- `tone_energy` (`src/jt65/decode.rs`): Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_tone_energy]`)*
- `unpack_call` (`src/jt65/decode.rs`): The callsign (or CQ, QRZ, DE) a 28-bit number stands for; `None` for the values this implementation does not unpack. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_unpack_call]`)*
- `unpack_grid` (`src/jt65/decode.rs`): The grid or report field a 16-bit number stands for. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `corrects_up_to_25_wrong_symbols_and_refuses_26_or_more` in `daemons/ham_digital_modes/tests/integration/jt65_decode.rs`.
  *(Reference: `src/jt65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_decode_unpack_grid]`)*
- `char_code` (`src/jt65/mod.rs`): Internal helper `char_code` of `src/jt65/mod.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_char_code]`)*
- `field_powers` (`src/jt65/mod.rs`): Powers of the generator of GF(64) (primitive polynomial x^6 + x + 1): `EXP[i]` is alpha^i for i in 0..63. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_field_powers]`)*
- `generator` (`src/jt65/mod.rs`): The 52 coefficients (lowest power first) of the generator polynomial, the product of (x - alpha^k) for k = 3..=53. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_generator]`)*
- `gf_mul` (`src/jt65/mod.rs`): Product in GF(64). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_gf_mul]`)*
- `grid_number` (`src/jt65/mod.rs`): The grid square of a four-character locator as the packed 15-bit number (the centre of its subsquare, longitude west, truncated). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_grid_number]`)*
- `interleave_inverse_for_decode` (`src/jt65/mod.rs`): The code word symbols in transmission order again, from the 63 received (Gray decoded) symbols: the inverse of [`interleave`]. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_interleave_inverse_for_decode]`)*
- `mul_alpha_power` (`src/jt65/mod.rs`): `c` times alpha^`e` in GF(64). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_mul_alpha_power]`)*
- `pack_call` (`src/jt65/mod.rs`): Pack one callsign into 28 bits; `None` if it is not a standard callsign (so the message is free text). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_pack_call]`)*
- `pack_grid` (`src/jt65/mod.rs`): Pack the grid or report field into 15 bits; `None` if it is neither (the message is then free text). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_pack_grid]`)*
- `pack_normalised` (`src/jt65/mod.rs`): Internal helper `pack_normalised` of `src/jt65/mod.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_pack_normalised]`)*
- `pack_text` (`src/jt65/mod.rs`): Pack free text (the first 13 characters) into `nc1`, `nc2` and the 16-bit `ng` with its text flag. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_pack_text]`)*
- `parse_int` (`src/jt65/mod.rs`): Internal helper `parse_int` of `src/jt65/mod.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt65_encode.rs`.
  *(Reference: `src/jt65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt65_mod_parse_int]`)*
- `find_candidates` (`src/jt9_rx.rs`): Candidate frames: (sync strength, first-symbol sample, sync tone Hz), strongest first, one per 3 Hz. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt9_decode.rs`.
  *(Reference: `src/jt9_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt9_rx_find_candidates]`)*
- `soft_bits` (`src/jt9_rx.rs`): Soft bits from the eight data-tone energies of one symbol (tone t = Gray code of the value + 1): log odds for the three bits of the value, most significant first. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt9_decode.rs`.
  *(Reference: `src/jt9_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt9_rx_soft_bits]`)*
- `tone_energy` (`src/jt9_rx.rs`): Energy at frequency `f` of `len` samples from `start`: the squared magnitude of the correlation with a complex exponential. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `a_clean_signal_decodes_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/jt9_decode.rs`.
  *(Reference: `src/jt9_rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt9_rx_tone_energy]`)*
- `interleave_map` (`src/jt_code.rs`): Positions the interleaver sends bit `i` to: the 8-bit bit-reversals of 0..=255 that are below 206, in order. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_tones_match_wsjtxs_own_encoder` in `daemons/ham_digital_modes/tests/integration/jt9_encode.rs`.
  *(Reference: `src/jt_code.rs` -> `[@ANCHOR: ham_digital_modes:dm_jt_code_interleave_map]`)*
- `baseband` (`src/msk144/rx.rs`): Mix to baseband at `fc` and low-pass (Hann-windowed sinc, 1 kHz cut-off, zero delay). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_baseband]`)*
- `correlate` (`src/msk144/rx.rs`): Sum over `t` of `c[at + i] * conj(t[i])`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_correlate]`)*
- `fine_freq` (`src/msk144/rx.rs`): Best frequency error (Hz, within `FREQ_SPAN`) of the baseband `c` for a frame starting at `start`, with the coherence of the two sync words at that error: the offset where they add up most. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_fine_freq]`)*
- `finish` (`src/msk144/rx.rs`): Decode 144 soft bits (the sum of one or more frames): check the sync words, scale to unit spread, run belief propagation on the 128 data bits. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_finish]`)*
- `frame_soft` (`src/msk144/rx.rs`): The 144 soft bits (positive = 1) of the frame at sample `start` of `c`, a baseband buffer whose carrier is `df` Hz off; carrier phase comes from the two sync words. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_frame_soft]`)*
- `pulse` (`src/msk144/rx.rs`): Internal helper `pulse` of `src/msk144/rx.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_pulse]`)*
- `soft_bits` (`src/msk144/rx.rs`): Matched-filter the 864 derotated samples of a frame into 144 soft bits (positive = 1). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_soft_bits]`)*
- `sync_template` (`src/msk144/rx.rs`): The 42-sample complex waveform of a sync word: even-numbered bits on the real arm, odd on the imaginary arm, half a pulse late (the first imaginary half pulse is only its second half). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_sync_template]`)*
- `try_frame` (`src/msk144/rx.rs`): Decode the frame at `start`, and failing that the sum of its soft bits with those of the neighbouring frames (a meteor ping usually spans several repeats of the same message). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_msk144_rx_try_frame]`)*
- `argmax` (`src/q65/decode.rs`): Internal helper `argmax` of `src/q65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_argmax]`)*
- `gf_mul` (`src/q65/decode.rs`): Internal helper `gf_mul` of `src/q65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_gf_mul]`)*
- `log_i0` (`src/q65/decode.rs`): ln of the modified Bessel function I0. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_log_i0]`)*
- `log_table` (`src/q65/decode.rs`): Internal helper `log_table` of `src/q65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_log_table]`)*
- `normalise` (`src/q65/decode.rs`): Internal helper `normalise` of `src/q65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_normalise]`)*
- `scaled` (`src/q65/decode.rs`): The distribution of `w * x` for a distribution of `x`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_scaled]`)*
- `times` (`src/q65/decode.rs`): Internal helper `times` of `src/q65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_times]`)*
- `tones_present` (`src/q65/decode.rs`): Whether the decoded code word's tones really are in the audio: their mean power must be at least 1.5 times the mean over all tones. Flat evidence (silence, leakage) ties every symbol at value 0 and so decodes to the all-zero code word; this refuses it. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_tones_present]`)*
- `wht` (`src/q65/decode.rs`): Internal helper `wht` of `src/q65/decode.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_wht]`)*
- `xor_conv` (`src/q65/decode.rs`): Distribution of the xor of two independent symbols (their probabilities convolved over xor, by Walsh-Hadamard transforms). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_decoder_recovers_every_oracle_code_word` in `daemons/ham_digital_modes/tests/integration/q65_decode.rs`.
  *(Reference: `src/q65/decode.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_decode_xor_conv]`)*
- `field_powers` (`src/q65/mod.rs`): Powers of the generator of GF(64) (primitive polynomial x^6 + x + 1): `EXP[i]` is alpha^i for i in 0..63. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_77_bits_become_twelve_six_bit_symbols_and_a_last_one_doubled` in `daemons/ham_digital_modes/tests/integration/q65_encode.rs`.
  *(Reference: `src/q65/mod.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_mod_field_powers]`)*
- `tone0_powers` (`src/q65/rx.rs`): Tone-0 power in each of the 85 symbols for one hypothesis (the direct DFT, no other tones). It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `the_loudest_tone_of_each_symbol_is_the_one_sent` in `daemons/ham_digital_modes/tests/integration/q65_rx.rs`.
  *(Reference: `src/q65/rx.rs` -> `[@ANCHOR: ham_digital_modes:dm_q65_rx_tone0_powers]`)*
- `put_bit` (`src/ysf_fich.rs`): Internal helper `put_bit` of `src/ysf_fich.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `crc_matches_the_oracle` in `daemons/ham_digital_modes/src/ysf_fich.rs`.
  *(Reference: `src/ysf_fich.rs` -> `[@ANCHOR: ham_digital_modes:dm_ysf_fich_put_bit]`)*
- `YsfCsd::offset` (`src/ysf_header.rs`): Internal helper `YsfCsd::offset` of `src/ysf_header.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `header_frames_match_the_oracle` in `daemons/ham_digital_modes/src/ysf_header.rs`.
  *(Reference: `src/ysf_header.rs` -> `[@ANCHOR: ham_digital_modes:dm_ysf_header_ysfcsd_offset]`)*
- `YsfParseError::fmt` (`src/ysf_reflector.rs`): Internal helper `YsfParseError::fmt` of `src/ysf_reflector.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `bad_datagrams_are_refused_without_panicking` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.
  *(Reference: `src/ysf_reflector.rs` -> `[@ANCHOR: ham_digital_modes:dm_ysf_reflector_ysfparseerror_fmt]`)*
- `get_number` (`src/ysf_reflector.rs`): Internal helper `get_number` of `src/ysf_reflector.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `every_packet_kind_round_trips` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.
  *(Reference: `src/ysf_reflector.rs` -> `[@ANCHOR: ham_digital_modes:dm_ysf_reflector_get_number]`)*
- `get_text` (`src/ysf_reflector.rs`): Internal helper `get_text` of `src/ysf_reflector.rs`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `long_and_odd_text_is_cut_and_made_printable` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.
  *(Reference: `src/ysf_reflector.rs` -> `[@ANCHOR: ham_digital_modes:dm_ysf_reflector_get_text]`)*
- `put_text` (`src/ysf_reflector.rs`): A text field of fixed width, space padded on the right; longer text is cut, characters outside printable ASCII become `?`. It is exercised through the public decoder and encoder paths of the same module, whose results depend on its output being right.
  Verified by `long_and_odd_text_is_cut_and_made_printable` in `daemons/ham_digital_modes/src/ysf_reflector.rs`.
  *(Reference: `src/ysf_reflector.rs` -> `[@ANCHOR: ham_digital_modes:dm_ysf_reflector_put_text]`)*
