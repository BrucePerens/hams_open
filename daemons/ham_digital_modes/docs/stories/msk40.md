# MSK40 short message (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `hashlittle` (msk144/msk40.rs): Jenkins lookup3 `hashlittle`, behind the 12-bit call-pair field.
  Verified by `hash_and_message_bits_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_hashlittle]`)*

- `call_hash` (msk144/msk40.rs): 12-bit hash of the call pair text.
  Verified by `hash_and_message_bits_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_call_hash]`)*

- `parse` (msk144/msk40.rs): Split `<CALL1 CALL2> report` into the pair and report index.
  Verified by `hash_and_message_bits_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_parse]`)*

- `encode32` (msk144/msk40.rs): 32-bit codeword for 16 message bits.
  Verified by `codewords_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_encode32]`)*

- `tones_from_bits` (msk144/msk40.rs): The 40 channel tones for 16 message bits.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_tones_from_bits]`)*

- `tones` (msk144/msk40.rs): The 40 channel tones for short-message text.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_tones]`)*

- `modulate` (msk144/msk40.rs): Audio of back-to-back short frames.
  Verified by `clean_round_trip_at_any_offset_and_frequency` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_modulate]`)*

- `bp_decode` (msk144/msk40.rs): Sum-product decode of 32 LLRs into 16 message bits.
  Verified by `bp_decodes_clean_and_damaged_codewords` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_bp_decode]`)*

- `decode` (msk144/msk40.rs): Find short messages whose hash matches a given call pair.
  Verified by `burst_in_noise_decodes_and_noise_alone_does_not` in `daemons/ham_digital_modes/tests/integration/msk40.rs`.
  *(Reference: `src/msk144/msk40.rs` -> `[@ANCHOR: msk40_decode]`)*

