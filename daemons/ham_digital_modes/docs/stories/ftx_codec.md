# FT8/FT4 shared codec functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `crc14` (crc.rs): CRC-14 of the 77 message bits (one bit per element, 0 or 1): polynomial 0x2757, zero initial value, computed over the 77 bits followed by 19 zero bits (5 pad + 14 augment).
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/crc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_crc14]`)*
- `crc_ok` (crc.rs): True if the 91 bits (77 message bits, 14 CRC bits) carry a correct CRC.
  Verified by `crc_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/crc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_crc_ok]`)*
- `generator` (ldpc.rs): Generator matrix as bit rows (`rows[i][j]` = message bit `j` takes part in parity bit `i`).
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_generator]`)*
- `encode174` (ldpc.rs): Systematic LDPC encode of 77 message bits: message, CRC-14, then 83 parity bits.
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_encode174]`)*
- `bp_decode` (ldpc.rs): Sum-product decode of 174 log-likelihood ratios (positive = bit 1). Returns the 77 message bits of the first codeword that satisfies every parity check and the CRC, within `max_iter` iterations.
  Verified by `bp_decodes_noisy_codewords` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:ftx_bp_decode]`)*
- `put` (message.rs): put
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_put]`)*
- `get` (message.rs): get
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_get]`)*
- `pack_call28` (message.rs): Standard call to its 28-bit number (call area digit at position 2 or 3, no leading Q).
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_call28]`)*
- `unpack_call28` (message.rs): Text of a 28-bit call number: a standard call, `DE`, `QRZ`, `CQ`, `CQ_nnn`, `CQ_xxxx`; a hashed call is shown as `<...>`. `None` for numbers that are not valid.
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack_call28]`)*
- `call_field` (message.rs): First word(s) to a call number: a call, `DE`, `QRZ`, `CQ`, `CQ nnn` or `CQ xxxx`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_call_field]`)*
- `grid_index` (message.rs): grid_index
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_grid_index]`)*
- `grid_text` (message.rs): grid_text
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_grid_text]`)*
- `report` (message.rs): report
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_report]`)*
- `pack_standard` (message.rs): Pack a standard (type 1/2) message: `call1 call2 [R] [grid | report | RRR | RR73 | 73]`.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_standard]`)*
- `pack_free_text` (message.rs): Free text: up to 13 characters of ` 0-9A-Z+-./?`, as a base-42 number in 71 bits, right-justified.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack_free_text]`)*
- `pack77` (message.rs): Pack message text (uppercased, runs of spaces collapsed) into the 77 message bits. Standard call messages become type 1 or 2, anything else up to 13 characters becomes free text.
  Verified by `packing_matches_wsjtx_bit_for_bit` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_pack77]`)*
- `unpack77` (message.rs): Text of the 77 message bits, or `None` for message types not supported yet or invalid fields.
  Verified by `unpacking_returns_the_message_wsjtx_would_send` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/message.rs` -> `[@ANCHOR: ham_digital_modes:ftx_unpack77]`)*
- `ft8_tones` (mod.rs): The 79 FT8 channel tones for message text, or `None` if the text cannot be packed.
  Verified by `ft8_tones_match_wsjtx` in `daemons/ham_digital_modes/tests/ftx_codec.rs`.
  *(Reference: `src/ftx/mod.rs` -> `[@ANCHOR: ham_digital_modes:ftx_ft8_tones]`)*
