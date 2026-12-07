# Codec2 fixed-point kernels anchored in slice 1

Pure integer computation; no I/O, locks or transmit path.

- `log2_q23_native` (fixed_point.rs): [`log2_q23`] for a 64-bit core: the straightforward 64-bit form, with the hardware leading-zero count and 64-bit shifts and products.
  Verified by `log2_and_exp2_q23_match_their_64_bit_reference_bit_for_bit` in `daemons/ham_codec2/src/codec2_3200/fixed_point.rs`.
  *(Reference: `src/codec2_3200/fixed_point.rs` -> `[@ANCHOR: ham_codec2:fixed_point_log2_q23_native]`)*
- `log2_q23_split32` (fixed_point.rs): [`log2_q23`] for a 32-bit core: normalisation in 32-bit halves with a table-based leading-zero count.
  Verified by `log2_and_exp2_q23_match_their_64_bit_reference_bit_for_bit` in `daemons/ham_codec2/src/codec2_3200/fixed_point.rs`.
  *(Reference: `src/codec2_3200/fixed_point.rs` -> `[@ANCHOR: ham_codec2:fixed_point_log2_q23_split32]`)*
- `power_bin_split` (nlp.rs): [`power_bin`] for a 32-bit core: squares from 32-bit limbs.
  Verified by `power_bin_kernels_agree_bit_for_bit` in `daemons/ham_codec2/src/codec2_3200/nlp.rs`.
  *(Reference: `src/codec2_3200/nlp.rs` -> `[@ANCHOR: ham_codec2:nlp_power_bin_split]`)*
