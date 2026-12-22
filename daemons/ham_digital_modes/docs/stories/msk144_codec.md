# MSK144 codec and transmit functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `crc13` (ldpc.rs): CRC-13 of the 77 message bits (one bit per element, 0 or 1): polynomial 0x15D7, zero initial value, computed over the 77 bits followed by 19 zero bits (6 pad + 13 augment).
  Verified by `codewords_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:msk144_crc13]`)*
- `crc_ok` (ldpc.rs): True if the 90 bits (77 message bits, 13 CRC bits) carry a correct CRC.
  Verified by `crc_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:msk144_crc_ok]`)*
- `generator` (ldpc.rs): Generator matrix as bit rows (`rows[i][j]` = bit `j` of message+CRC takes part in parity bit `i`).
  Verified by `codewords_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:msk144_generator]`)*
- `encode128` (ldpc.rs): Systematic LDPC encode of 77 message bits: message, CRC-13, then 38 parity bits.
  Verified by `codewords_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:msk144_encode128]`)*
- `bp_decode` (ldpc.rs): Sum-product decode of 128 log-likelihood ratios (positive = bit 1). Returns the 77 message bits of the first codeword that satisfies every parity check and the CRC within `max_iter` iterations, with the number of its bits that disagree with the hard decisions of the input.
  Verified by `bp_decodes_noisy_codewords` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:msk144_bp_decode]`)*
- `frame_bits` (mod.rs): The 144 frame bits for a 128-bit codeword: sync word, codeword bits 0-47, sync word, bits 48-127.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/mod.rs` -> `[@ANCHOR: ham_digital_modes:msk144_frame_bits]`)*
- `tones_from_bits` (mod.rs): The 144 channel tones (0 = low tone, 1 = high tone, a tone at 500 Hz below or above the centre frequency) for 77 message bits. The frame bits alternate between the in-phase and quadrature arms of offset QPSK; the tone is the product rule below, which is the same signal as MSK.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/mod.rs` -> `[@ANCHOR: ham_digital_modes:msk144_tones_from_bits]`)*
- `tones` (mod.rs): The 144 channel tones for message text, or `None` if the text cannot be packed.
  Verified by `tones_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/mod.rs` -> `[@ANCHOR: ham_digital_modes:msk144_tones]`)*
- `modulate` (mod.rs): Audio of `frames` consecutive transmissions of the tones: continuous-phase FSK with tones at `centre - 500` and `centre + 500` Hz, 6 samples per tone at 12 kHz, peak amplitude `amp`.
  Verified by `audio_is_continuous_fsk_at_the_two_tones` in `daemons/ham_digital_modes/tests/integration/msk144_codec.rs`.
  *(Reference: `src/msk144/mod.rs` -> `[@ANCHOR: ham_digital_modes:msk144_modulate]`)*
