# Fano decoder functions (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `fano_decode` (fano.rs): Decode the 206 code bits of the K=32 rate 1/2 code, given as log odds, to the 12 message symbols by sequential decoding with a threshold step and a cycle limit; `None` when the search is given up.
  Verified by `soft_decisions_decode_at_5_3_and_1_db` in `daemons/ham_digital_modes/tests/integration/fano_decode.rs`.
  *(Reference: `src/fano.rs` -> `[@ANCHOR: ham_digital_modes:fano_decode]`)*
- `bit_metric` (fano.rs): Metric of a code bit `c` given the log odds `llr`: log2(P(c | received) / P(c)) minus the rate.
  Verified by `soft_decisions_decode_at_5_3_and_1_db` in `daemons/ham_digital_modes/tests/integration/fano_decode.rs`.
  *(Reference: `src/fano.rs` -> `[@ANCHOR: ham_digital_modes:fano_llr_bit_metric]`)*
