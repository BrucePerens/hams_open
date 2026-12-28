# FST4 and FST4W codec functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `crc24` (ldpc.rs): CRC-24 of `bits` (one bit per element, 0 or 1): polynomial 0x100065B, zero initial value, plain division of the bits followed by 24 zero bits.
  Verified by `crc_and_information_bits_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_crc24]`)*
- `crc_ok` (ldpc.rs): True if `info` (message bits followed by their 24 CRC bits, MSB first) carries a correct CRC.
  Verified by `crc_detects_a_flipped_bit` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_crc_ok]`)*
- `build` (ldpc.rs): Expand a code's generator rows and parity-check tables.
  Verified by `code_words_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_code_tables]`)*
- `encode_info` (ldpc.rs): Systematic encode: the information bits, then one parity bit per generator row.
  Verified by `code_words_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_encode_info]`)*
- `info101` (ldpc.rs): The information bits of an FST4 message: the 77 message bits XORed with the scrambling vector, then their CRC-24 (101 bits).
  Verified by `crc_and_information_bits_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_info101]`)*
- `info74` (ldpc.rs): The information bits of an FST4W message: the 50 message bits, then their CRC-24 (74 bits).
  Verified by `crc_and_information_bits_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_info74]`)*
- `encode101` (ldpc.rs): The 240-bit LDPC(240,101) code word of an FST4 message: scrambled message, CRC-24, 139 parity bits.
  Verified by `code_words_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_encode101]`)*
- `encode74` (ldpc.rs): The 240-bit LDPC(240,74) code word of an FST4W message: message, CRC-24, 166 parity bits.
  Verified by `code_words_match_wsjtx` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_encode74]`)*
- `bp_info` (ldpc.rs): Sum-product decode of 240 log-likelihood ratios (positive = bit 1) with the given code, up to `max_iter` iterations; the first word that satisfies every check and the CRC is returned as its information bits with the number of its bits that disagree with the hard decisions of the input. Gives up early when the number of unsatisfied checks stops falling (as WSJT-X does).
  Verified by `bp_decodes_noisy_code_words_and_rejects_noise` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_bp_info]`)*
- `bp_decode101` (ldpc.rs): Decode an FST4 word: the 77 message bits and the count of bits that disagree with the hard decisions of the input, or `None`.
  Verified by `bp_decodes_noisy_code_words_and_rejects_noise` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_bp_decode101]`)*
- `bp_decode74` (ldpc.rs): Decode an FST4W word: the 50 message bits and the count of bits that disagree with the hard decisions of the input, or `None`.
  Verified by `bp_decodes_noisy_code_words_and_rejects_noise` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_bp_decode74]`)*
- `osd_info` (ldpc.rs): Ordered-statistics decode: the 240 bits are ranked by the size of their LLR, the generator matrix of the code over its `kmsg` message bits is reduced so that the most reliable independent bits are the information set, and every word that differs from the hard decisions of that set in at most `order` (0, 1 or 2) of those bits is compared with the received hard decisions by the summed |LLR| of the bits that differ. The closest word is returned (as its scrambled message bits) with the number of its bits that disagree with the hard decisions of the input, provided that number is at most `max_errors`: a word a hundred or so bits from the received one is what the closest of a few thousand unrelated code words looks like, so it is not a decode.
  Verified by `ordered_statistics_decoding_corrects_what_bp_cannot_and_refuses_noise` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_osd_info]`)*
- `osd_decode101` (ldpc.rs): Ordered-statistics decode of an FST4 word (see `osd_info`), order 0, 1 or 2: the 77 message bits and the count of bits that disagree with the hard decisions of the input.
  Verified by `ordered_statistics_decoding_corrects_what_bp_cannot_and_refuses_noise` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_osd_decode101]`)*
- `osd_decode74` (ldpc.rs): Ordered-statistics decode of an FST4W word (see `osd_info`), order 0, 1 or 2: the 50 message bits and the count of bits that disagree with the hard decisions of the input.
  Verified by `ordered_statistics_decoding_corrects_what_bp_cannot_and_refuses_noise` in `daemons/ham_digital_modes/tests/integration/fst4_codec.rs`.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_osd_decode74]`)*

## Internal helpers

- `xor_into` (ldpc.rs): Adds the second 256-bit vector into the first over GF(2), used for the row operations of the ordered-statistics decoder.
  Verified by `xor_into_adds_over_gf2` in the module's tests.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_xor_into]`)*
- `message_generator` (ldpc.rs): Takes a code and its true message length and returns the code word of every unit message with its CRC bits filled in, the generator matrix that ordered-statistics decoding reduces.
  Verified by `message_generator_gives_systematic_words_with_their_crc` in the module's tests.
  *(Reference: `src/fst4/ldpc.rs` -> `[@ANCHOR: ham_digital_modes:fst4_message_generator]`)*
