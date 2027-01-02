# Story: DMR 4FSK demodulator (ham_digital_modes)

As the author of the DMR receiver, I want discriminator samples turned into 33 byte bursts for `dmr_burst_decode`, so that the receive path from audio to caller ID has no gap. Written from ETSI TS 102 361-1: 4800 symbols per second, two bits per symbol, 132 symbols per burst with the 24 symbol sync in the middle, symbol levels +3, +1, -1, -3 (deviation +1944, +648, -648, -1944 Hz) for the dibits 01, 00, 10, 11. The mapping and the fact that every sync pattern uses only the outer levels were checked against the open MMDVM sources (read for the facts, nothing copied). Tests use a synthetic transmitter and the burst the MMDVM firmware publishes.

### `dmr_dibit_level` [@ANCHOR: ham_digital_modes:dmr_dibit_level]

Ideal level (+3, +1, -1, -3) of a dibit. **Signature:** `pub fn dmr_dibit_level(dibit: u8) -> f32`. Verified by `dibit_levels_follow_the_standard_and_every_sync_uses_only_the_outer_levels`.

### `DmrDemodBurst` [@ANCHOR: ham_digital_modes:DmrDemodBurst]

One burst found: first symbol sample index, matched sync, correlation quality and the 33 bytes. Verified by `the_published_burst_comes_back_bit_exact_at_several_rates`.

### `dmr_demod` [@ANCHOR: ham_digital_modes:dmr_demod]

Correlates every sample position with the eight sync patterns (Pearson, so gain and offset drop out; at least 0.85), takes the correlation peak (parabolic refinement) as the symbol timing, fits gain and offset on the sync symbols, and slices the 132 symbols. Only bursts wholly inside the buffer are returned. Needs at least 2 samples per symbol; the rate need not be an exact multiple of 4800. **Signature:** `pub fn dmr_demod(samples: &[f32], sample_rate: f32) -> Vec<DmrDemodBurst>`. Verified by `the_published_burst_comes_back_bit_exact_at_several_rates`, `gain_offset_and_noise_do_not_matter_and_decode_reaches_the_slot_type`, `three_bursts_in_a_row_and_a_voice_sync_are_all_found_in_order` and `silence_noise_and_a_cut_off_burst_give_nothing`. Not done: a discriminator, clock drift tracking over long buffers, inverted polarity.

## Internal helpers

- `at` (dmr_demod.rs): Takes the samples and a fractional position and returns the linearly interpolated sample, or nothing outside the signal; the signal must not be empty.
  Verified by `at_interpolates_inside_the_signal_only` in the module's tests.
  *(Reference: `src/dmr_demod.rs` -> `[@ANCHOR: ham_digital_modes:dmr_demod_at]`)*
- `sync_score` (dmr_demod.rs): Takes the samples, a start position, the samples per symbol and the sync target vectors, and returns the best pattern with its correlation; gain and offset drop out, and a flat or out-of-range window gives nothing.
  Verified by `sync_score_picks_the_pattern_whatever_the_gain_and_offset` in the module's tests.
  *(Reference: `src/dmr_demod.rs` -> `[@ANCHOR: ham_digital_modes:dmr_sync_score]`)*

For audio that arrives in pieces (a relay's receive path), `DmrDemodReceiver` does the same a piece at a time and
reports each burst once: [@ANCHOR: ham_digital_modes:DmrDemodReceiver],
[@ANCHOR: ham_digital_modes:dmr_demod_receiver_new], [@ANCHOR: ham_digital_modes:dmr_demod_receiver_push].
