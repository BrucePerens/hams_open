# JTTY encoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `base36_value` (source.rs): base36_value
  Verified by `golden_words_encode_exactly` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_base36_value]`)*
- `token_fields` (source.rs): Spec section 6: base-36 token with its length bit; `None` unless 2 or 3 characters.
  Verified by `golden_words_encode_exactly` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_token_fields]`)*
- `token_text` (source.rs): token_text
  Verified by `golden_words_encode_exactly` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_token_text]`)*
- `pack_call28` (source.rs): Spec section 4.1: pack a standard call into call28 (`None` if it is not a valid JTTY call).
  Verified by `call28_round_trips_and_rejects_non_standard_calls` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_pack_call28]`)*
- `unpack_call28` (source.rs): Inverse of [`pack_call28`]; `None` for special tokens, hashes and anything that does not repack.
  Verified by `call28_round_trips_and_rejects_non_standard_calls` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_unpack_call28]`)*
- `grid_code` (source.rs): grid_code
  Verified by `golden_words_encode_exactly` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_grid_code]`)*
- `grid_text` (source.rs): grid_text
  Verified by `golden_words_decode_and_render` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_grid_text]`)*
- `struct30` (source.rs): struct30
  Verified by `golden_words_encode_exactly` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_struct30]`)*
- `encode_atom` (source.rs): Encode one atom into the 34-bit payload; `eom` marks the last atom of a message. `None` if any field is outside the spec's valid ranges.
  Verified by `golden_words_encode_exactly` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_encode_atom]`)*
- `decode_word` (source.rs): Decode and validate a 34-bit payload (after FEC and CRC): `(atom, eom)`, or `None` if the word is invalid in version 1 (spec section 4: sentinel, reserved bit, unassigned or out-of-range).
  Verified by `golden_words_decode_and_render` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_decode_word]`)*
- `decode_struct30` (source.rs): decode_struct30
  Verified by `golden_words_decode_and_render` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_decode_struct30]`)*
- `render` (source.rs): Canonical rendering of a structured atom (no trailing space), or the five TEXT5 characters.
  Verified by `golden_words_decode_and_render` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_atom_render]`)*
- `render_message` (source.rs): Spec section 5: concatenate the renderings of a decoded atom sequence into the displayed message (structured atoms add one trailing space, TEXT5 is verbatim; trailing blanks stripped; 80 chars).
  Verified by `packed_messages_render_back_to_the_normalised_text` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/source.rs` -> `[@ANCHOR: ham_digital_modes:jtty_render_message]`)*
- `normalize_text` (pack.rs): Spec section 7: uppercase, drop characters outside the TEXT5 alphabet (replaced by `#`), squeeze runs of spaces and strip both ends. Input is cut to 80 characters first.
  Verified by `packing_uses_the_documented_frame_counts` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/pack.rs` -> `[@ANCHOR: ham_digital_modes:jtty_normalize_text]`)*
- `atom_key` (pack.rs): atom_key
  Verified by `packing_uses_the_documented_frame_counts` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/pack.rs` -> `[@ANCHOR: ham_digital_modes:jtty_atom_key]`)*
- `decimal` (pack.rs): decimal
  Verified by `packing_uses_the_documented_frame_counts` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/pack.rs` -> `[@ANCHOR: ham_digital_modes:jtty_decimal]`)*
- `candidates` (pack.rs): Every compact atom that could start at the beginning of `rest` (the text from a token start).
  Verified by `packing_uses_the_documented_frame_counts` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/pack.rs` -> `[@ANCHOR: ham_digital_modes:jtty_candidates]`)*
- `pack_text` (pack.rs): Spec section 7: the minimum-frame atom sequence for `raw` (normalised first), or `None` when the text is empty or needs more than 16 frames. Equal-cost choices prefer a structured atom, then the longest consumed span, then the lowest atom key.
  Verified by `packing_uses_the_documented_frame_counts` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/pack.rs` -> `[@ANCHOR: ham_digital_modes:jtty_pack_text]`)*
- `crc12` (wire.rs): CRC-12 of the 34 payload bits (MSB first), spec section 3 step 1.
  Verified by `crc_is_zero_remainder_and_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_crc12]`)*
- `info_bits` (wire.rs): The 46 information bits (payload then CRC) as a 46-bit integer, first bit most significant.
  Verified by `crc_is_zero_remainder_and_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_info_bits]`)*
- `tone_of_bits` (wire.rs): Tone (0..=3) for a coded bit pair `(c0, c1)`: Gray mapping 00, 01, 11, 10.
  Verified by `crc_is_zero_remainder_and_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_tone_of_bits]`)*
- `parity` (wire.rs): parity
  Verified by `crc_is_zero_remainder_and_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_parity]`)*
- `tbcc_encode` (wire.rs): Tail-biting encode of 46 information bits into 46 data tones (spec section 3 step 2-3).
  Verified by `frame_has_sync_then_46_tail_biting_tones` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_tbcc_encode]`)*
- `frame_tones` (wire.rs): The 59 channel tones of one frame: sync pattern then 46 coded tones.
  Verified by `frame_has_sync_then_46_tail_biting_tones` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_frame_tones]`)*
- `pulse` (wire.rs): Gaussian frequency pulse of the GFSK filter (BT = 2), `t` in symbol periods.
  Verified by `synthesis_has_the_documented_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_pulse]`)*
- `modulate` (wire.rs): Continuous-phase Gaussian FSK audio for a tone sequence: tone `k` is at `f0 + 31.25 k` Hz, unit amplitude, with a raised-cosine ramp of `NSPS / 8` samples at both ends.
  Verified by `synthesis_has_the_documented_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/wire.rs` -> `[@ANCHOR: ham_digital_modes:jtty_modulate]`)*
- `encode_message` (mod.rs): Payloads (34-bit, EOM set on the last) for a message, or `None` if it cannot be packed.
  Verified by `synthesis_has_the_documented_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/mod.rs` -> `[@ANCHOR: ham_digital_modes:jtty_encode_message]`)*
- `message_tones` (mod.rs): Channel tones of a whole transmission: the 59-symbol frames back to back.
  Verified by `synthesis_has_the_documented_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/mod.rs` -> `[@ANCHOR: ham_digital_modes:jtty_message_tones]`)*
- `synthesize` (mod.rs): Audio (12 kHz mono) for a message with tone 0 at `f0` Hz.
  Verified by `synthesis_has_the_documented_length_and_tone_frequencies` in `daemons/ham_digital_modes/tests/integration/jtty_encode.rs`.
  *(Reference: `src/jtty/mod.rs` -> `[@ANCHOR: ham_digital_modes:jtty_synthesize]`)*
