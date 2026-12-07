
## Codec2 1600 fixed-point LSP quantiser

### `quantise_dim_fixed` [@ANCHOR: ham_codec2:quantise_dim_fixed]

Finds the nearest level of one evenly spaced scalar quantiser dimension for a target frequency, entirely in Q23 `i64` arithmetic so the
Codec2 1600 encoder runs with no floating point. It rounds `(target - start) / step` to the nearest integer using integer division
(add half a step, then truncate) and clamps the index to the valid range. A target at or below `start` maps to level 0. It is called once
per LSP dimension by `encode_lsps_scalar_fixed`.

| Argument | Type | Meaning |
|---|---|---|
| `start_q23` | `i64` | Frequency in Hz (Q23) of level 0 for this dimension. |
| `step_q23` | `i64` | Spacing between levels in Hz (Q23); must be positive, every real step is. |
| `levels` | `u32` | Number of levels; the result is clamped to `0..levels`. Must be at least 1 or the `levels - 1` underflows. |
| `target_hz_q23` | `i64` | The frequency to quantise, in Hz (Q23). |

**Returns:** the level index as `u32`, always below `levels`.

**Errors:** none returned. A zero `step_q23` divides by zero and panics; the real tables never contain one.

**Special concerns:** pure integer code, a genuine integer division being a no-FPU operation. No sign-dependent branch is needed because
the step is always positive and negative differences are handled first.

**Signature:** `fn quantise_dim_fixed(start_q23: i64, step_q23: i64, levels: u32, target_hz_q23: i64) -> u32`

**See also:** test `encode_then_decode_recovers_the_same_quantised_value_for_every_real_index_fixed`.
*(Reference: `src/codec2_1600/lsp_quantiser.rs`)*

## Codec2 3200 model and analysis

### `Model::new` [@ANCHOR: Model::new]

Builds the float harmonic model of one 10 ms sub-frame for a fundamental frequency `wo` and a voicing flag. The harmonic count `l` is
`PI / wo` truncated and capped at `MAX_AMP` (80); the amplitudes `a` start at zero and the phases `phi` at unit real (1 + 0j), ready for
the analysis to fill in. It is compiled only with the `std` feature and is the float reference that `ModelFixed::new` is checked against.

| Argument | Type | Meaning |
|---|---|---|
| `wo` | `f32` | Fundamental frequency in radians per sample. A zero gives `PI/0 = +inf`, which saturates to `MAX_AMP`. |
| `voiced` | `bool` | Whether the sub-frame is voiced. |

**Returns:** a `Model` with `wo`, `l`, `a: [f32; MAX_AMP + 1]` (all 0.0), `phi: [Complex32; MAX_AMP + 1]` (all 1+0j) and `voiced`. Index 0
of the arrays is unused.

**Errors:** none; a NaN `wo` casts to `l = 0`.

**Special concerns:** pure, no allocation (fixed arrays).

**Signature:** `pub fn new(wo: f32, voiced: bool) -> Self`

**See also:** test `model_fixed_new_agrees_with_model_new_within_one_harmonic_on_every_real_wo_index`; anchor `ModelFixed::new`.
*(Reference: `src/codec2_3200/envelope.rs`)*

### `ModelFixed::new` [@ANCHOR: ModelFixed::new]

The Q23 integer twin of `Model::new`, used by the no-float Codec2 3200 path. It computes the harmonic count as `pi_q23() / wo_q23.max(1)`
capped at `MAX_AMP`, so a zero `wo_q23` is treated as one and saturates to the same maximum count the float version reaches through
IEEE infinity. It also precomputes `k_q23 = synth_k_q23(wo)`, the Q23 value of `wo * FFT_ENC / TAU` the synthesis uses to find FFT (fast Fourier transform) bins.

| Argument | Type | Meaning |
|---|---|---|
| `wo_q23` | `i64` | Fundamental in radians per sample, Q23. Valid models stay below 2^22 (wo no larger than 2 pi / 20). |
| `voiced` | `bool` | Voicing flag. |

**Returns:** a `ModelFixed` with `wo`, `k_q23`, `l`, `a: [i64; MAX_AMP + 1]` zero, `phi: [ComplexQ23; MAX_AMP + 1]` set to `re = 1 << 23`,
`im = 0`, and `voiced`. The type and constructor are crate-private.

**Errors:** none; a negative `wo_q23` is clamped to 1 by `max(1)` and also saturates.

**Special concerns:** pure integer code with fixed arrays, no float, no allocation.

**Signature:** `pub(crate) fn new(wo_q23: i64, voiced: bool) -> Self`

**See also:** test `model_fixed_new_agrees_with_model_new_within_one_harmonic_on_every_real_wo_index`; anchor `Model::new`.
*(Reference: `src/codec2_3200/envelope.rs`)*

### `Encoder::shift_in` [@ANCHOR: Encoder::shift_in]

Slides the float reference encoder's pitch-analysis history window left by one 10 ms step and appends the new samples as floats. The
window `sn` holds `M_PITCH` (320) samples; `copy_within` moves the last 240 to the front and the newest `N_SAMP` (80) samples are written
at the end. `Encoder::encode` calls it twice per 20 ms frame, once for each 80-sample half, before each analysis sub-step.

| Argument | Type | Meaning |
|---|---|---|
| `new_samples` | `&[i16]` | The newest 80 16-bit samples, oldest first. |

**Returns:** nothing; it mutates `self.sn`.

**Errors:** none. A slice shorter than 80 leaves the unreplaced tail of the window holding the previously shifted values (the `zip` stops
early); a longer slice is truncated.

**Special concerns:** private to the encoder, pure, `&mut self` so one encoder per thread.

**Signature:** `fn shift_in(&mut self, new_samples: &[i16])`

**See also:** anchor `Encoder::encode`; the Codec2 encode/decode tests in `src/codec2_3200/mod.rs`, which cite it.
*(Reference: `src/codec2_3200/floating_reference/mod.rs`)*

### `lsp_dim_value_hz` [@ANCHOR: ham_codec2:lsp_dim_value_hz]

Converts one quantiser level of one LSP dimension into the delta frequency it stands for, in Hz. Levels below the dimension's
`breakpoint` are `step1 * (level + 1)`; beyond it the value is `step1 * breakpoint + step2 * (level - breakpoint + 1)`, the second step
size serving the widened dimensions. Both `decode_lsps_delta_scalar` and the float quantiser's nearest-level search use it.

| Argument | Type | Meaning |
|---|---|---|
| `dim` | `&LspDim` | The dimension: `step1` and `step2` (Hz, `f32`) and `breakpoint` (level count, `u32`). `step1 == step2` for a uniform dimension. |
| `level` | `u32` | Quantiser level, 0 to 31 (`LSP_LEVELS` is 32). |

**Returns:** the delta in Hz as `f32` (not yet cumulative; the decoder sums the dimensions).

**Errors:** none; a level above 31 is not rejected and just extends the staircase.

**Special concerns:** compiled with the `std` feature only; pure.

**Signature:** `pub(crate) fn lsp_dim_value_hz(dim: &LspDim, level: u32) -> f32`

**See also:** test `decode_lsps_delta_scalar_fixed_matches_the_float_version_within_quantization_noise_on_real_captured_indices`.
*(Reference: `src/codec2_3200/quantise.rs`)*

### `div_round_i64` [@ANCHOR: ham_codec2:div_round_i64]

Integer division with round-to-nearest, halves away from zero, for a positive divisor, in the fixed-point voicing detector. It adds
(or for a negative numerator subtracts) half the divisor before the truncating divide. The detector uses it for the noise-floor
exponential average update, dividing by `NOISE_BETA_DIVISOR` (20, an exact 1/20 for the 0.05 smoothing).

| Argument | Type | Meaning |
|---|---|---|
| `n` | `i64` | Numerator, any sign. |
| `d` | `i64` | Divisor; must be positive. |

**Returns:** `n / d` rounded to nearest as `i64`.

**Errors:** none returned; `debug_assert!(d > 0)` fires in debug builds, and a zero divisor panics in all builds.

**Special concerns:** pure; `n + half` is not overflow checked, fine for the energies it receives.

**Signature:** `fn div_round_i64(n: i64, d: i64) -> i64`

**See also:** test `is_voiced_fixed_matches_is_voiced_on_every_real_scenario_this_module_is_validated_against`; sibling `div_round_i128`.
*(Reference: `src/codec2_3200/voicing.rs`)*

### `div_round_i128` [@ANCHOR: ham_codec2:div_round_i128]

The same round-to-nearest divide, half away from zero, widened to `i128` and narrowed to `i64`, for the one true division in the
fixed-point Levinson-Durbin LPC recursion (`k = -(...)/e`). The divisor `e` is always positive by construction, because it starts
positive and is only multiplied by `(1 - k^2) >= 0` with `k` clamped to `[-1, 1]`. `spectral_bridge.rs` also calls it for its regression slope.

| Argument | Type | Meaning |
|---|---|---|
| `n` | `i128` | Numerator, any sign. |
| `d` | `i128` | Divisor; must be positive. |

**Returns:** the rounded quotient as `i64`; the cast truncates if the quotient exceeds `i64`, which the recursion's bounds prevent.

**Errors:** none returned; `debug_assert!(d > 0)` in debug builds, and a zero divisor panics.

**Special concerns:** pure; the narrowing cast is unchecked.

**Signature:** `fn div_round_i128(n: i128, d: i128) -> i64`

**See also:** test `white_noise_correction_measurably_improves_the_worst_case_amplification_margin`; sibling `div_round_i64`.
*(Reference: `src/codec2_3200/lpc.rs`)*

## Codec2 3200 pitch estimator (nlp)

### `design_lowpass` [@ANCHOR: ham_codec2:design_lowpass]

Designs the anti-alias low-pass FIR used before the pitch estimator decimates its input by `NLP_DEC` (5). It builds a 25-tap
windowed-sinc filter, a Hann window times the sinc of the given cutoff, centred on the middle tap, then divides every tap by the sum so
the DC gain is exactly 1. The float reference filter is built once from it (`0.5 / NLP_DEC` cycles per sample, so 0.1) and cached; the
fixed path quantises the same taps to Q23.

| Argument | Type | Meaning |
|---|---|---|
| `taps` | `usize` | Filter length; must equal `LPF_TAPS` (25) or the fixed array index and the Hann denominator go wrong (a value above 25 panics). |
| `cutoff` | `f32` | Cutoff in cycles per original-rate sample. |

**Returns:** `[f32; 25]` of coefficients, symmetric, summing to 1.0.

**Errors:** none returned.

**Special concerns:** `std` feature only; computed once, not per frame, so its float trigonometry is off the real-time path.

**Signature:** `pub(crate) fn design_lowpass(taps: usize, cutoff: f32) -> [f32; LPF_TAPS]`

**See also:** test `decimate_fixed_matches_the_float_decimate_on_realistic_amplitude_input`; anchors `lowpass_coeffs`, `decimate`.
*(Reference: `src/codec2_3200/nlp.rs`)*

### `dc_notch_fixed` [@ANCHOR: ham_codec2:dc_notch_fixed]

One step of the first-order DC-blocking notch the pitch estimator applies to the squared speech samples, in integers. The output is
`y = x - mem_x + (a * mem_y) >> 23` rounded, with both memories updated. Only the notch coefficient `a` (`NLP_NOTCH_A_Q23`) is Q23; the
samples are plain squared-sample magnitudes, descaled after the multiply. `a * mem_y` fits `i64` because `a` is at most 2^23 and a squared
`i16` sample is at most about 1.07e9.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i64` | The current squared sample. |
| `mem_x` | `&mut i64` | Previous input; set to `x`. |
| `mem_y` | `&mut i64` | Previous output; set to the result. |

**Returns:** the notched value `y` as `i64`.

**Errors:** none.

**Special concerns:** state lives in the caller's per-stream estimator (`mem_x_fixed`, `mem_y_fixed`), so one state per stream and no sharing between threads.

**Signature:** `fn dc_notch_fixed(x: i64, mem_x: &mut i64, mem_y: &mut i64) -> i64`

**See also:** test `dc_notch_fixed_matches_the_float_dc_notch_on_realistic_amplitude_input`.
*(Reference: `src/codec2_3200/nlp.rs`)*

### `rshift_round_i128` [@ANCHOR: nlp:rshift_round_i128]

A rounding right shift of an `i128` accumulator that narrows the result to `i64` and `debug_assert!`s that it fits. The `nlp:` prefix
keeps it distinct from `fixed_fft.rs`, which defines its own same-named function with its own callers. In `nlp.rs` this version is
compiled only under `cfg(test)`, where the decimator and FFT tests use it as the exact reference; production code that needs a result
wider than `i64` uses `rshift_round_i128_wide` instead.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i128` | The accumulator. |
| `n` | `u32` | Shift count, at least 1 (the rounding constant is `1 << (n - 1)`). |

**Returns:** `(x + 2^(n-1)) >> n` as `i64`.

**Errors:** the `debug_assert!` fires in debug builds when the result does not fit `i64`, with a message pointing at the wide variant; in
release the cast silently wraps.

**Special concerns:** pure; test-only in this file.

**Signature:** `fn rshift_round_i128(x: i128, n: u32) -> i64`

**See also:** tests `decimate_fixed_matches_the_float_decimate_on_realistic_amplitude_input`, `fft_fixed_power_spectrum_matches_a_float_fft_on_a_multi_tone_input`.
*(Reference: `src/codec2_3200/nlp.rs`)*

### `rshift_round_i128_wide` [@ANCHOR: ham_codec2:rshift_round_i128_wide]

The same rounding right shift, but it keeps the full `i128` width. It exists for the sub-multiple threshold in `correct_sub_multiples_fixed`,
`CNLP * gmax`, which can exceed `i64::MAX` at full-scale input and once silently wrapped, corrupting the pitch decision. The name is unique
in the repository, so its anchor needs no prefix.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i128` | The accumulator, such as `cnlp * gmax`. |
| `n` | `u32` | Shift count, at least 1. |

**Returns:** `(x + 2^(n-1)) >> n` as `i128`.

**Errors:** none; `n` of 0 underflows the shift and panics in debug builds.

**Special concerns:** pure.

**Signature:** `fn rshift_round_i128_wide(x: i128, n: u32) -> i128`

**See also:** test `nlp_fixed_agrees_with_the_float_reference_at_full_scale_amplitude`, which fails if the narrowing version is used there.
*(Reference: `src/codec2_3200/nlp.rs`)*

## Codec2 3200 fixed-point FFT arithmetic helpers (fixed_fft)

### `ComplexQ23::mag_sq_raw` [@ANCHOR: fixed_fft:ComplexQ23_mag_sq_raw]

The squared magnitude `re^2 + im^2` of a Q23 complex value in Q46, left unshifted. It is computed with `u64` arithmetic when both parts are
under 2^31 in magnitude (each square then stays under 2^62 and the sum under 2^63) and with `i128` otherwise; the two paths return the
same number. Its caller in the envelope code, `mag_sq_q23`, shifts the result back to Q23.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `ComplexQ23` | Value with `re` and `im` as `i64` Q23. |

**Returns:** `i128`, the exact sum of squares.

**Errors:** none; exact for every `i64` pair.

**Special concerns:** pure; the fast path avoids a 128-bit multiply that is slow on 32-bit cores.

**Signature:** `pub(crate) fn mag_sq_raw(self) -> i128`

**See also:** test `complex_mul_and_mag_sq_fast_paths_match_the_i128_forms`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `twiddle_mul` [@ANCHOR: fixed_fft:twiddle_mul]

Multiplies a Q23 twiddle factor `(wr, wi)` by a complex value `(br, bi)` and rounds back to Q23, the core multiply of a radix-2 butterfly.
When both parts of the operand are under 2^38 in magnitude the products fit `i64` (under 2^62) and are rounded in `i64`; otherwise the exact
`i128` form runs. The result is bit-identical either way. The `i128` path is kept because decoding pseudo-random garbage bitstreams was
measured reaching 2^67 in a butterfly.

| Argument | Type | Meaning |
|---|---|---|
| `wr`, `wi` | `i64` | Twiddle real and imaginary parts, Q23 (magnitude at most 2^23). |
| `br`, `bi` | `i64` | The complex operand. |

**Returns:** `(re, im)` of `w * b`, rounded with `(x + 2^22) >> 23`.

**Errors:** none.

**Special concerns:** `#[inline(always)]`, called per butterfly from the generic `bf`, so it is on the real-time path; pure.

**Signature:** `fn twiddle_mul(wr: i64, wi: i64, br: i64, bi: i64) -> (i64, i64)`

**See also:** test `twiddle_mul_matches_the_exact_i128_product_either_side_of_the_i64_switch`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `mode_for_sum` [@ANCHOR: fixed_fft:mode_for_sum]

Picks the kernel for one transform from the sum of the absolute values of its input components. Below `I32_SUM_LIMIT` (2^29) every
intermediate fits 32 bits and it returns `MODE_I32`; below `I64_SUM_LIMIT` (2^39) it returns `I64_KERNEL`, which is the native-64-bit
form on 64-bit targets and the split 32-bit-halves form on 32-bit ones; above that it returns `MODE_CHECKED`, the exact checked path.

| Argument | Type | Meaning |
|---|---|---|
| `sum` | `u64` | Sum of the magnitudes of the input values, from `sum_abs`. |

**Returns:** a `u8` mode constant. The bound on the 64-bit limit is `|w| * |b|` of at most 2^23 times sqrt(2) * 2^39, under 2^62.6.

**Errors:** none; every `sum` maps to a mode.

**Special concerns:** called once per transform (`fft_fixed` and the sparse variants), so a wrong threshold would silently overflow; the
test pins the limits exactly.

**Signature:** `fn mode_for_sum(sum: u64) -> u8`

**See also:** test `mode_for_sum_switches_at_exactly_the_documented_limits`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `mul_w_x` [@ANCHOR: fixed_fft:mul_w_x]

Multiplies a 24-bit signed twiddle `w` by an `i64` value `x` using only 32-bit multiplies, for targets with no 64-bit multiplier. It forms
the low 64 bits of the product as two 32-bit words: one signed-by-unsigned 32x32 product of `w` with the low word of `x`, plus the cross
term `w * high(x)` (wrapping), because the part of that product above bit 64 is discarded anyway. The pair equals the plain 64-bit product.

| Argument | Type | Meaning |
|---|---|---|
| `w` | `i32` | Twiddle, 24-bit signed. |
| `x` | `i64` | Value to multiply. |

**Returns:** `(low: u32, high: i32)` words of `w * x` truncated to 64 bits.

**Errors:** none; the result is only meaningful when the true product fits `i64`.

**Special concerns:** pure.

**Signature:** `fn mul_w_x(w: i32, x: i64) -> (u32, i32)`

**See also:** test `split_word_multiplies_equal_the_plain_64_bit_arithmetic`; used by `mul_round_i64`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `umul_x` [@ANCHOR: fixed_fft:umul_x]

Multiplies an unsigned 24-bit constant `c` by an `i64` value `x` into the low 64 bits of the product, as (low, high) 32-bit words: one full
32x32 to 64 unsigned product for the low word of `x` and one 32-bit product for its high word. Because `c` is unsigned no sign
corrections are needed, which is why the inverse transform, whose twiddles it can arrange to be positive magnitudes, uses it.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `u32` | Unsigned multiplier, under 2^24. |
| `x` | `i64` | Value; its two's-complement bits are used. |

**Returns:** `(low: u32, high: u32)`.

**Errors:** none.

**Special concerns:** pure; the pair is the two's-complement 64-bit product, so interpret `high` as signed when a signed result is wanted.

**Signature:** `fn umul_x(c: u32, x: i64) -> (u32, u32)`

**See also:** test `split_word_multiplies_equal_the_plain_64_bit_arithmetic`; used by `twiddle_sums`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `mul_round_i64` [@ANCHOR: fixed_fft:mul_round_i64]

Computes `(w1*x1 + w2*x2 + 2^22) >> 23` on 32-bit halves: the Q23-rounded two-term sum the generic butterfly `bf` needs in the 32-bit-halves mode, for 24-bit twiddles
`w1`, `w2` and `i64` values whose weighted sum is under 2^62. It calls `mul_w_x` twice, adds the pairs with carry, adds the rounding
constant, and shifts the 64-bit pair right by 23 (an arithmetic shift). It is bit-identical to the plain `i64` expression.

| Argument | Type | Meaning |
|---|---|---|
| `w1`, `w2` | `i32` | 24-bit signed twiddle components. |
| `x1`, `x2` | `i64` | Values whose weighted sum magnitude is under 2^62. |

**Returns:** the rounded sum as `i64`.

**Errors:** none; outside the documented bound the result wraps.

**Special concerns:** pure; exists only to avoid 64-bit multiplies on RV32 and Cortex-M class cores.

**Signature:** `fn mul_round_i64(w1: i32, x1: i64, w2: i32, x2: i64) -> i64`

**See also:** test `split_word_multiplies_equal_the_plain_64_bit_arithmetic`; anchors `fixed_fft:mul_w_x`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `twiddle_sums` [@ANCHOR: fixed_fft:twiddle_sums]

Returns the two exact 64-bit sums of an inverse-transform twiddle multiply with first-quadrant twiddle `(c, -s)`, where `c` and `s` are
positive: `A = c*x - s*y` and `B = c*y + s*x`, the real and imaginary parts of `w * (x + j y)` before rounding, each as a (low, high)
pair of 32-bit words. It uses four `umul_x` calls and carries by hand; the caller `block_inv_i64` then rounds
the pairs with `round_shift` or `round_shift_neg`.

| Argument | Type | Meaning |
|---|---|---|
| `c`, `s` | `u32` | Unsigned cosine and sine magnitudes of the twiddle, Q23. |
| `x`, `y` | `i64` | Real and imaginary parts of the data value. |

**Returns:** `((al, ah), (bl, bh))`, the low and high words of `A` and `B`.

**Errors:** none; the result is the true sum modulo 2^64.

**Special concerns:** pure, `#[inline(always)]`.

**Signature:** `fn twiddle_sums(c: u32, s: u32, x: i64, y: i64) -> ((u32, u32), (u32, u32))`

**See also:** test `twiddle_sums_and_the_rounded_shifts_equal_the_exact_i128_values`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `round_shift` [@ANCHOR: fixed_fft:round_shift]

Turns a 64-bit value held as (low, high) 32-bit words into its Q23-rounded value `(v + 2^22) >> 23` as an `i64`, using an arithmetic
shift. It adds the rounding constant to the low word with carry into the high word, then shifts the pair. It is the finishing step after
`twiddle_sums` for the real and imaginary outputs of an inverse butterfly.

| Argument | Type | Meaning |
|---|---|---|
| `(lo, hi)` | `(u32, u32)` | Low and high words of the 64-bit value `v`. |

**Returns:** `(v + 2^22) >> 23` as `i64`.

**Errors:** none; the result must fit `i64` or wraps, which the caller's magnitude bounds guarantee.

**Special concerns:** pure.

**Signature:** `fn round_shift((lo, hi): (u32, u32)) -> i64`

**See also:** test `twiddle_sums_and_the_rounded_shifts_equal_the_exact_i128_values`; sibling `round_shift_neg`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

### `round_shift_neg` [@ANCHOR: fixed_fft:round_shift_neg]

The rounded Q23 shift of the negation of a 64-bit (low, high) value: `(2^22 - v) >> 23`. It saves the separate negate that would otherwise
precede `round_shift`; the inverse butterfly needs `-B` for the real output of the upper-half twiddles, so it passes the sum pair
straight in. The subtraction borrows across the two words by hand.

| Argument | Type | Meaning |
|---|---|---|
| `(lo, hi)` | `(u32, u32)` | Low and high words of the 64-bit value `v`. |

**Returns:** the rounded shift of `-v` as `i64`.

**Errors:** none.

**Special concerns:** pure. The edge case `v = i64::MIN` negates to itself in two's complement, outside the intended range.

**Signature:** `fn round_shift_neg((lo, hi): (u32, u32)) -> i64`

**See also:** test `twiddle_sums_and_the_rounded_shifts_equal_the_exact_i128_values`; sibling `round_shift`.
*(Reference: `src/codec2_3200/fixed_fft.rs`)*

## Codec2 3200 small integer helpers (fixed_point, nlp, envelope, synthesis)

### `clz_nonzero` [@ANCHOR: ham_codec2:clz_nonzero]

Counts the leading zero bits of a nonzero `u32` with two range steps and a 256-byte table (`CLZ8`). A core without a count-leading-zeros
instruction (RV32IMC, Cortex-M0 or M3 class) expands `leading_zeros` into a much longer sequence, and `log2_q23` runs it about a
thousand times per frame. The first step tests for 16 leading zero bits and shifts, the second for 8, and the table finishes the top byte.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `u32` | Value; must be nonzero (zero is outside the contract, and `log2_q23` never passes it). |

**Returns:** the count of leading zero bits, 0 to 31.

**Errors:** none; it must equal `leading_zeros` for every nonzero input.

**Special concerns:** `#[inline(always)]`, pure.

**Signature:** `fn clz_nonzero(x: u32) -> u32`

**See also:** test `clz_nonzero_equals_leading_zeros_for_nonzero_values`.
*(Reference: `src/codec2_3200/fixed_point.rs`)*

### `table_is_non_decreasing` [@ANCHOR: ham_codec2:table_is_non_decreasing]

A `const fn` that returns whether a lookup table never steps down. Compile-time `const _: () = assert!(...)` lines apply it to
`LOG2_LUT_Q23` and `EXP2_LUT_FRAC_Q23` so the build fails if either interpolation table is ever edited to a non-monotone state; the
interpolation arithmetic in `log2_q23` and its inverse assumes `t1 - t0` is never negative.

| Argument | Type | Meaning |
|---|---|---|
| `t` | `&[i32; LOG2_LUT_SIZE]` | The table, `LOG2_LUT_SIZE` = 257 entries (`LOG2_LUT_BITS` 8). |

**Returns:** `true` when every entry is at least its predecessor.

**Errors:** none; the failure mode is a compile error at the assertion sites.

**Special concerns:** runs only at compile time and in its test.

**Signature:** `const fn table_is_non_decreasing(t: &[i32; LOG2_LUT_SIZE]) -> bool`

**See also:** test `table_is_non_decreasing_accepts_the_real_tables_and_rejects_one_step_down`.
*(Reference: `src/codec2_3200/fixed_point.rs`)*

### `window_fits_i32` [@ANCHOR: ham_codec2:window_fits_i32]

A `const fn` that checks that every entry of an `i64` window table survives a round trip through `i32`. A compile-time assertion applies it
to `NLP_LOWPASS_Q23`, which lets `decimate_fixed` use 32-bit kernels whose 32x32 to 64 products are only valid when the coefficients
fit 32 bits. An empty slice returns true.

| Argument | Type | Meaning |
|---|---|---|
| `w` | `&[i64]` | The table to check. |

**Returns:** `true` when `w[i] as i32 as i64 == w[i]` for every `i`.

**Errors:** none; failure shows as a compile error at the assertion.

**Special concerns:** compile time only.

**Signature:** `const fn window_fits_i32(w: &[i64]) -> bool`

**See also:** test `window_fits_i32_is_true_only_when_every_entry_fits`.
*(Reference: `src/codec2_3200/nlp.rs`)*

### `window_is_bounded` [@ANCHOR: ham_codec2:window_is_bounded]

A `const fn` that checks that every entry of a Q23 window table lies within plus or minus 1.0 (`1 << 23`). Compile-time assertions apply it
to `SYNTH_PARZEN_Q23` and, with the `codec2_16k_bridge` feature, `SB_PARZEN_Q23`; the guarantee is what lets `mul_q23` bound its product
and what keeps the synthesis overlap-add from overflowing.

| Argument | Type | Meaning |
|---|---|---|
| `w` | `&[i64]` | The window table, Q23. |

**Returns:** `true` when no entry exceeds 1.0 in magnitude.

**Errors:** none; failure is a compile error.

**Special concerns:** compile time only.

**Signature:** `const fn window_is_bounded(w: &[i64]) -> bool`

**See also:** test `window_is_bounded_accepts_the_q23_unit_range_and_rejects_beyond`; anchor `ham_digital_modes:mul_q23`.
*(Reference: `src/codec2_3200/synthesis.rs`)*

### `square_words` [@ANCHOR: ham_codec2:square_words]

Squares a 64-bit magnitude into two 64-bit words (low, high), the full 128-bit square, from three 32x32 to 64 products. A core with only
32-bit multiplies cannot do better, and the compiler's own 128-bit multiply is several times longer. With `x = h*2^32 + l`, the square is
`l*l + 2^33 * h*l + 2^64 * h*h`; the low word takes the carry of the middle term. `power_bin_split` calls it.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `u64` | Magnitude (callers pass `unsigned_abs()` of an `i64`). |

**Returns:** `(low, high)` words of `x * x`.

**Errors:** none; exact for every `u64`.

**Special concerns:** pure, `#[inline(always)]`.

**Signature:** `fn square_words(x: u64) -> (u64, u64)`

**See also:** test `square_words_and_power_bin_are_the_exact_wide_squares`; anchor `ham_digital_modes:power_bin`.
*(Reference: `src/codec2_3200/nlp.rs`)*

### `power_bin` [@ANCHOR: ham_codec2:power_bin]

The pitch estimator's power of one spectrum bin, `re^2 + im^2`, as an exact `i128`. It dispatches on `NATIVE_64_BIT`: 64-bit targets
use `power_bin_native` (plain 128-bit products) and 32-bit targets use `power_bin_split`, which builds each square from 32-bit limbs
with `square_words`. Both forms are compiled everywhere and tested against each other.

| Argument | Type | Meaning |
|---|---|---|
| `re`, `im` | `i64` | Real and imaginary parts of the bin, as left by the integer FFT. |

**Returns:** the exact sum of squares as `i128`.

**Errors:** none.

**Special concerns:** pure; the dispatch is a compile-time constant, so there is no run-time branch cost.

**Signature:** `fn power_bin(re: i64, im: i64) -> i128`

**See also:** test `square_words_and_power_bin_are_the_exact_wide_squares`.
*(Reference: `src/codec2_3200/nlp.rs`)*

### `mag_sq_q23` [@ANCHOR: ham_codec2:mag_sq_q23]

The squared magnitude of one LPC-spectrum bin, `re^2 + im^2`, rounded to Q23, on whichever of three paths fits the operands. If both
parts fit `i32` it uses two signed 32x32 to 64 squares; else, if both are under 2^31, unsigned 32-bit squares in `u64`; otherwise it
falls back to `ComplexQ23::mag_sq_raw` and an `i128` rounded shift. A transform of real LPC coefficients always lands in the first path.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `ComplexQ23` | A bin of the LPC spectrum, `re` and `im` as `i64` Q23. |

**Returns:** the squared magnitude in Q23 as `i64`, rounded to nearest.

**Errors:** none; the three paths give the same value (the test checks all).

**Special concerns:** private to `envelope.rs`, pure.

**Signature:** `fn mag_sq_q23(c: ComplexQ23) -> i64`

**See also:** test `mag_sq_q23_equals_the_exact_rounded_square_on_every_path`.
*(Reference: `src/codec2_3200/envelope.rs`)*

### `mul_q23` [@ANCHOR: ham_codec2:mul_q23]

Multiplies a transform output `x` by a Q23 window value `w` and shifts back: `(x * w) >> 23`. `w` is at most 2^23 in magnitude, checked at
compile time for both windows by `window_is_bounded`, so when `|x|` is under 2^40 the product stays under 2^63 and plain `i64` is
used; larger values widen to `i128`. The synthesis overlap-add calls it per sample.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i64` | Transform output sample. |
| `w` | `i64` | Window value, Q23, magnitude at most `1 << 23`. |

**Returns:** the product shifted right by 23 (arithmetic, floor) as `i64`.

**Errors:** none; the two paths are equal where both are valid.

**Special concerns:** pure, `#[inline(always)]`, on the real-time path.

**Signature:** `fn mul_q23(x: i64, w: i64) -> i64`

**See also:** test `mul_q23_equals_the_exact_product_either_side_of_the_i64_switch`; anchor `ham_digital_modes:window_is_bounded`.
*(Reference: `src/codec2_3200/synthesis.rs`)*

## Codec2 3200 fixed-point FFT kernels (fixed_fft, internal stages)

### `bf` [@ANCHOR: fixed_fft:bf]

The generic radix-2 decimation-in-time butterfly, used by every stage that has no cheaper form. It reads the pair `(a, b)` and the twiddle `w`, computes
`v = w * b` rounded to Q23, and writes `a' = a + v`, `b' = a - v`. Called from `block` for every position other than the two exactly
representable twiddles. The arithmetic is chosen at compile time by `MODE`: 32-bit scaled or plain, 64-bit native, 64-bit split into halves, or the
exact checked `twiddle_mul` (which switches to `i128` for very large values).

| Argument | Type | Meaning |
|---|---|---|
| `ar`, `ai` | `&mut i64` | Real and imaginary parts of the lower element, Q23, updated in place |
| `br`, `bi` | `&mut i64` | Real and imaginary parts of the upper element, Q23, updated in place |
| `(wr, wif)` | `(i32, i32)` | Table twiddle, `(cos, -sin)` for the forward transform, Q23; the inverse applies `wi = -wif` |

**Returns:** nothing; the four values are overwritten.
**Errors:** none; the checked mode is exact, and the 32-bit and 64-bit modes are only selected when the value-sum bounds hold.
**Special concerns:** `#[inline(always)]`; `MODE_I32` requires every value under 2^29 and a twiddle strictly under 2^23 in magnitude (see `twiddles_below_unity`).
**Signature:** `fn bf<const FWD: bool, const MODE: u8>(ar, ai, br, bi: &mut i64, (wr, wif): (i32, i32))`
**See also:** test `butterfly_kernels_agree_bit_for_bit`; `bf_one`, `bf_quarter`, `i32_twiddle_scaled`, `fixed_fft:twiddle_mul`.

### `bf_one` [@ANCHOR: fixed_fft:bf_one]

The butterfly for the twiddle `1` (position `j == 0` of every block), where the multiply is the identity (`(x * 2^23 + 2^22) >> 23 == x`) and only an add
and a subtract remain. `block` calls it for the first pair of each block, so it is the cheapest butterfly and runs once per block per stage. It
is bit-identical to `bf` with the table entry for `j == 0`, in every mode and both directions, which is what makes skipping the multiply safe.

| Argument | Type | Meaning |
|---|---|---|
| `ar`, `ai` | `&mut i64` | Lower element, Q23, replaced by `a + b` |
| `br`, `bi` | `&mut i64` | Upper element, Q23, replaced by `a - b` |

**Returns:** nothing.
**Errors:** none; plain `i64` addition, so the caller must keep values under the bound for its mode (every mode's bound is far below `i64::MAX`).
**Special concerns:** `#[inline(always)]`, no side effects.
**Signature:** `fn bf_one(ar, ai, br, bi: &mut i64)`
**See also:** test `optimized_fft_is_bit_identical_to_the_textbook_i128_loop`; `bf`, `bf_quarter`, `block`.

### `bf_quarter` [@ANCHOR: fixed_fft:bf_quarter]

The butterfly for the quarter-turn twiddle at `j == half/2`, whose table entry is exactly `(0, -2^23)`, that is `-j` for the forward transform and `+j` for the
inverse. Multiplying by `-j` only swaps the components and flips a sign, so no multiply or rounding is needed. `block` and `block_inv_i64` call it
for the middle pair of each block; the result is bit-identical to `bf` at that position.

| Argument | Type | Meaning |
|---|---|---|
| `FWD` | const `bool` | Forward (multiply by `-j`) or inverse (`+j`) |
| `ar`, `ai` | `&mut i64` | Lower element, Q23, replaced by `a + w b` |
| `br`, `bi` | `&mut i64` | Upper element, Q23, replaced by `a - w b` |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`; exact for any `i64` values whose sums do not overflow.
**Signature:** `fn bf_quarter<const FWD: bool>(ar, ai, br, bi: &mut i64)`
**See also:** test `optimized_fft_is_bit_identical_to_the_textbook_i128_loop`; `bf_one`, `block`.

### `block` [@ANCHOR: fixed_fft:block]

Merges one block of one stage: the `len` positions starting at `base` hold two finished half-size transforms (`lo` is the first `len/2`, `hi` the second)
and are combined in place into one transform of size `len`. It does `bf_one` at `j == 0`, `bf_quarter` at `j == half/2` and `bf` for every other `j` with
the twiddle `tw[j * step]`. When `hi_zero` is set (sparse input) the upper half is all zero, every butterfly is `(a, a)`, and the block is a plain copy.
Called by `stage_dense` (test oracle), `stage_prefix` and `stage_sparse`.

| Argument | Type | Meaning |
|---|---|---|
| `re`, `im` | `&mut [i64]` | Whole transform arrays, Q23, in bit-reversed order before the stage |
| `tw` | `&[(i32, i32)]` | Twiddle table `(wr, wif)` for the transform size |
| `base` | `usize` | First position of this block |
| `len` | `usize` | Block size, a power of two; a literal in the hot monomorphisations, a run-time value in the compact loops |
| `step` | `usize` | `N / len`, the stride into `tw` |
| `hi_zero` | `bool` | Upper half is all zero; copy the lower half up instead of multiplying |

**Returns:** nothing.
**Errors:** panics on out-of-range slice indices only (a caller bug).
**Special concerns:** `#[inline(always)]`; writes only `base..base + len`.
**Signature:** `fn block<const FWD: bool, const MODE: u8>(re, im, tw, base, len, step, hi_zero)`
**See also:** test `optimized_fft_is_bit_identical_to_the_textbook_i128_loop`; `bf`, `bf_one`, `bf_quarter`, `block_inv_i64`.

### `block_inv_i64` [@ANCHOR: fixed_fft:block_inv_i64]

`block` specialised for the inverse direction in the 64-bit mode (every value under 2^39), with no sign corrections in the multiplies. For the
inverse table `wi = -wif > 0` everywhere, `wr > 0` for `j < half/2` and `wr < 0` above it, so each product uses unsigned magnitudes. For `j < q` the product
is `(A, B)` from `twiddle_sums`; for `j > q` it is `(-B', -A')` for the sign-flipped twiddle with the data components swapped. With `SYM` true the table must be
`quadrant_symmetric` and the upper quadrant reuses first-quadrant entries by an exact quarter-turn rotation of the data. Bit-identical to the generic butterfly.

| Argument | Type | Meaning |
|---|---|---|
| `SYM` | const `bool` | The table is quadrant-symmetric (the decoder's, not the pitch estimator's) |
| `re`, `im` | `&mut [i64]` | Transform arrays, Q23, updated in the block |
| `tw` | `&[(i32, i32)]` | Twiddle table |
| `base`, `len`, `step` | `usize` | Block start, block size, table stride (`N / len`) |

**Returns:** nothing.
**Errors:** none at run time; a table without the stated signs or symmetry would give wrong integers, which the const checks `quadrant_symmetric` and `twiddles_below_unity` guard.
**Special concerns:** only valid when the value sum is under `I64_SUM_LIMIT` (2^39); callers select it with `mode_for_sum`. `#[inline(always)]`.
**Signature:** `fn block_inv_i64<const SYM: bool>(re, im, tw, base, len, step)`
**See also:** test `optimized_fft_is_bit_identical_to_the_textbook_i128_loop`; `block_inv_i64_pruned`, `quadrant_symmetric`, `fixed_fft:twiddle_sums`.

### `block_inv_i64_pruned` [@ANCHOR: fixed_fft:block_inv_i64_pruned]

`block_inv_i64` for a non-symmetric table, writing only the outputs that the const `PRUNE` keeps. The pitch estimator reads only bins 0 to 128 of a
512-point transform, so its last stage (`PRUNE_LAST`) and the stage before it (`PRUNE_PENULTIMATE`) skip everything those bins do not depend on. Every
written value uses exactly the arithmetic of `block_inv_i64`, so it is bit-identical; the other positions are left unspecified for the caller.

| Argument | Type | Meaning |
|---|---|---|
| `PRUNE` | const `u8` | `PRUNE_LAST` (1) or `PRUNE_PENULTIMATE` (2): which stage's output is pruned |
| `MODE` | const `u8` | `MODE_I64` or `MODE_I64_NATIVE` |
| `re`, `im`, `tw`, `base`, `len`, `step` | as `block_inv_i64` | Same meaning |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** called by `stage_prefix` only when `PRUNE`, the inverse direction, a 64-bit mode and `len` equal to `N` or `N / 2`. Positions it skips hold stale data.
**Signature:** `fn block_inv_i64_pruned<const PRUNE: u8, const MODE: u8>(re, im, tw, base, len, step)`
**See also:** test `sparse_prefix_fft_is_bit_identical_to_the_dense_reference`; `pitch_fft_512`, `stage_prefix`.

### `stage_prefix` [@ANCHOR: fixed_fft:stage_prefix]

One stage of the sparse-prefix transform, for natural-order input nonzero only in `0..nz`. The block of `len` positions holding natural indices `r, r + step, ...`
(`step = N / len`) sits at bit-reversed position `bitrev[r]`; it is all zero when `r >= nz`, and its upper half is zero when `r + step >= nz`. Zero blocks are never
touched (their parent sees a zero upper half), and a block with a zero upper half is a run of one repeated input already written by `scatter_prefix`, so it is skipped
too. Only blocks with `r + step < nz` get a butterfly block, so the arrays need no clearing. It picks `block_inv_i64_pruned`, `block_inv_i64` or `block`.

| Argument | Type | Meaning |
|---|---|---|
| `N`, `FWD`, `MODE`, `PRUNE` | const | Size, direction, arithmetic mode, and whether to prune for the pitch estimator |
| `re`, `im` | `&mut [i64; N]` | Transform arrays |
| `tw`, `bitrev` | slices | Twiddle table and bit-reversal table |
| `len` | `usize` | Block size of this stage |
| `nz` | `usize` | Count of nonzero leading inputs |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`; arrays must have been filled by `scatter_prefix` first.
**Signature:** `fn stage_prefix<const N, const FWD, const MODE, const PRUNE>(re, im, tw, bitrev, len, nz)`
**See also:** test `sparse_prefix_fft_is_bit_identical_to_the_dense_reference`; `stages_prefix_hot`, `stages_prefix_loop`, `prefix_fill_len`.

### `stages_prefix_hot` [@ANCHOR: fixed_fft:stages_prefix_hot]

Runs every stage of the sparse-prefix transform with the stage length as a literal, by expanding `stage_prefix` for lengths 2, 4, ... 1024 (those not
above `N`). Literals make every address, trip count and twiddle stride a compile-time constant, which is the fast path used by the production LPC-spectrum
and pitch calls (via `prefix_forward_i32_hot` and `pitch_prefix_i64_hot`). It is larger in code than `stages_prefix_loop`.

| Argument | Type | Meaning |
|---|---|---|
| `N`, `FWD`, `MODE`, `PRUNE` | const | As `stage_prefix` |
| `re`, `im` | `&mut [i64; N]` | Scattered input, replaced by the transform |
| `tw`, `bitrev` | slices | Tables |
| `nz` | `usize` | Nonzero leading inputs |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`.
**Signature:** `fn stages_prefix_hot<const N, const FWD, const MODE, const PRUNE>(re, im, tw, bitrev, nz)`
**See also:** test `pitch_transform_matches_the_dense_reference_in_both_64_bit_kernels`; `stages_prefix_loop`, `stage_prefix`.

### `stages_prefix_loop` [@ANCHOR: fixed_fft:stages_prefix_loop]

The compact fallback of `stages_prefix_hot`: one copy of the stage loop per size, direction and mode, with the stage length a run-time variable that doubles
from 2 to `N`. It is `#[inline(never)]` and used for the cold modes (inputs too large for the fast paths) by `prefix_general`, where code size matters
more than speed. It never prunes (`PRUNE` is false) and computes the same integers as the hot form.

| Argument | Type | Meaning |
|---|---|---|
| `N`, `FWD`, `MODE` | const | Size, direction, arithmetic mode |
| `re`, `im` | `&mut [i64; N]` | Scattered input, replaced by the transform |
| `tw`, `bitrev` | slices | Tables |
| `nz` | `usize` | Nonzero leading inputs |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** no side effects beyond the arrays.
**Signature:** `fn stages_prefix_loop<const N, const FWD, const MODE>(re, im, tw, bitrev, nz)`
**See also:** test `sparse_prefix_fft_is_bit_identical_to_the_dense_reference`; `prefix_general`.

### `prefix_general` [@ANCHOR: fixed_fft:prefix_general]

The compact, any-mode form of the sparse-prefix transform for an arbitrary twiddle table (the decoder's, or the pitch estimator's). It sums the input
magnitudes, picks the mode with `mode_for_sum`, scatters each input with `scatter_prefix` and runs `stages_prefix_loop`. It is the fallback of
`pitch_fft_512_kernel` (and, through `fft_fixed_sparse_prefix`, of `fft_fixed_sparse_prefix_forward`) when the input is too large for the fast kernels.

| Argument | Type | Meaning |
|---|---|---|
| `input` | `&[i64]` | Real samples in natural order, Q23; the rest of the transform input is zero |
| `re`, `im` | `&mut [i64; N]` | Output arrays; need no clearing |
| `forward` | `bool` | Transform direction |
| `tw`, `bitrev` | slices | Twiddle and bit-reversal tables |

**Returns:** nothing; the arrays hold the full transform.
**Errors:** a debug assertion requires `1 <= nz <= N`; otherwise none, it is exact for any input within `i64`.
**Special concerns:** deterministic, no allocation.
**Signature:** `fn prefix_general<const N: usize>(input: &[i64], re, im, forward: bool, tw, bitrev)`
**See also:** test `sparse_prefix_fft_is_bit_identical_to_the_dense_reference`; `fft_fixed_sparse_prefix`.

### `scatter_prefix` [@ANCHOR: fixed_fft:scatter_prefix]

Places the real input value `v` for natural index `k` at its bit-reversed position `bitrev[k]`, and fills the `fill` consecutive positions of the block that
stay constant while its upper half is zero (see `prefix_fill_len`) with `v`; the imaginary part is set to zero there. This single write replaces
copying the value up stage by stage and means no array needs clearing beforehand. Called once per nonzero input by the sparse-prefix transforms.

| Argument | Type | Meaning |
|---|---|---|
| `re`, `im` | `&mut [i64; N]` | Output arrays |
| `bitrev` | `&[u16]` | Bit-reversal table |
| `k` | `usize` | Natural index of the input, `k < nz` |
| `fill` | `usize` | Run length from `prefix_fill_len` |
| `v` | `i64` | Real input value, Q23 |

**Returns:** nothing.
**Errors:** panics if `bitrev[k] + fill` exceeds `N` (a caller bug).
**Special concerns:** `#[inline(always)]`.
**Signature:** `fn scatter_prefix<const N: usize>(re, im, bitrev, k, fill, v)`
**See also:** test `sparse_prefix_fft_is_bit_identical_to_the_dense_reference`; `scatter_prefix_short`, `prefix_fill_len`.

### `scatter_prefix_short` [@ANCHOR: fixed_fft:scatter_prefix_short]

`scatter_prefix` for the pitch estimator, whose runs are all short (8 entries): the imaginary zeros are stored inline instead of with `fill(0)`.
A `fill(0)` compiles to a call to `memset`, whose call overhead dominates on a core without an optimised library (the 32-bit targets). The zero is opaque to the
optimiser on purpose, because a loop that stores a literal zero is turned back into that call. The result is identical to `scatter_prefix`.

| Argument | Type | Meaning |
|---|---|---|
| `re`, `im` | `&mut [i64; N]` | Output arrays |
| `bitrev` | `&[u16]` | Bit-reversal table |
| `k`, `fill`, `v` | as `scatter_prefix` | Natural index, run length (short), value |

**Returns:** nothing.
**Errors:** panics on out-of-range index (caller bug).
**Special concerns:** `#[inline(always)]`; called by `pitch_fft_512_kernel`.
**Signature:** `fn scatter_prefix_short<const N: usize>(re, im, bitrev, k, fill, v)`
**See also:** test `pitch_transform_matches_the_dense_reference_in_both_64_bit_kernels`; `scatter_prefix`.

### `prefix_fill_len` [@ANCHOR: fixed_fft:prefix_fill_len]

A `const fn` giving the length of the run of identical values that block `r` holds while its upper half is still all zero: the block then contains just input `r`
repeated, so it can be written directly. The block exists (`r < N / len`) and has a zero upper half (`r + N / len >= nz`) exactly while `len <= N / max(nz - r, r + 1)`;
this returns the largest such power of two. It builds the per-input fill table `FillLens` evaluated at compile time for each `(N, NZ)` pair.

| Argument | Type | Meaning |
|---|---|---|
| `n` | `usize` | Transform size |
| `nz` | `usize` | Count of nonzero leading inputs |
| `r` | `usize` | Natural index of the block (residue) |

**Returns:** `usize`, the run length (a power of two, at least 1).
**Errors:** none; pure and const-evaluable.
**Special concerns:** compile-time only in production.
**Signature:** `const fn prefix_fill_len(n: usize, nz: usize, r: usize) -> usize`
**See also:** test `const_table_checks_accept_the_real_tables_and_reject_broken_ones`; `scatter_prefix`.

### `fft_fixed_sparse_prefix_forward` [@ANCHOR: fixed_fft:fft_fixed_sparse_prefix_forward]

`fft_fixed_sparse_prefix` with the nonzero count `NZ` a compile-time constant and the forward direction: the production LPC-spectrum call. It sums the
magnitudes of the input; when the sum is under `I32_SUM_LIMIT` (always, for real LPC coefficients) it scatters with the constant `FillLens` table and runs the whole
transform in one fully specialised instance (`prefix_forward_i32_hot`), where every block position, copy decision and twiddle stride is a constant.
Otherwise it falls back to `fft_fixed_sparse_prefix`.

| Argument | Type | Meaning |
|---|---|---|
| `input` | `&[i64; NZ]` | The `NZ` leading real inputs, Q23 |
| `re`, `im` | `&mut [i64; N]` | Output arrays, fully overwritten |

**Returns:** nothing; same integers as `fft_fixed` on the zero-padded input.
**Errors:** none.
**Special concerns:** `pub(crate)`; needs `Size<N>: FftTables`; no locks, no allocation.
**Signature:** `pub(crate) fn fft_fixed_sparse_prefix_forward<const N: usize, const NZ: usize>(input: &[i64; NZ], re, im)`
**See also:** test `sparse_prefix_fft_is_bit_identical_to_the_dense_reference`; `fft_fixed_sparse_prefix`.

### `pitch_fft_512_kernel` [@ANCHOR: fixed_fft:pitch_fft_512_kernel]

`pitch_fft_512` with the "values under 2^39" kernel named by the const `K` (`MODE_I64` or `MODE_I64_NATIVE`), so the tests can run both on the same inputs and
require identical output. It sums the input, and if under `I64_SUM_LIMIT` scatters with `scatter_prefix_short` and runs `pitch_prefix_i64_hot` (pruned
inverse stages with the pitch estimator's own twiddle table); otherwise it uses `prefix_general`. Only bins 0 to 128 are meaningful afterwards.

| Argument | Type | Meaning |
|---|---|---|
| `NZ` | const `usize` | Number of nonzero leading inputs (the estimator's window) |
| `K` | const `u8` | Kernel: `MODE_I64` or `MODE_I64_NATIVE` |
| `input` | `&[i64; NZ]` | Windowed real samples, Q23 |
| `re`, `im` | `&mut [i64; FFT_ENC]` | 512-point output arrays |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** private; production code calls `pitch_fft_512`, which fixes `K = I64_KERNEL`.
**Signature:** `fn pitch_fft_512_kernel<const NZ: usize, const K: u8>(input, re, im)`
**See also:** test `pitch_transform_matches_the_dense_reference_in_both_64_bit_kernels`; `stages_prefix_hot`.

### `SparseInverse_put` [@ANCHOR: fixed_fft:SparseInverse_put]

Method `SparseInverse::put`: sets spectrum bin `b` (`1 <= b < N / 2`) and its conjugate mirror `N - b`. The value goes straight to the bit-reversed positions
`bitrev[b]` and `bitrev[N - b]` (the mirror with its imaginary part negated), the occupancy flags for both bins are set, and a running upper bound of the
transform's value sum grows by `2 * (|re| + |im|)`. A later `put` at the same bin overwrites the earlier one, as the dense fill did.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut SparseInverse<N>` | The builder; owns the flag words and the sum bound |
| `b` | `usize` | Bin index, `1 <= b < N / 2` |
| `v` | `ComplexQ23` | Bin value, Q23 |

**Returns:** nothing.
**Errors:** panics on `b` out of range (caller bug).
**Special concerns:** `#[inline(always)]`; the overwritten bin still counts in the sum bound, which only loosens it.
**Signature:** `pub(crate) fn put(&mut self, b: usize, v: ComplexQ23)`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `SparseInverse_run_kernel`.

### `SparseInverse_run_kernel` [@ANCHOR: fixed_fft:SparseInverse_run_kernel]

Method `SparseInverse::run_kernel`, the body of `run`: consumes the builder, runs `fold_flags`, clears either half of the buffers that the flags show to be entirely zero
(so the ordinary last stage applies), then, when the sum bound is under `I64_SUM_LIMIT`, runs `sparse_inverse_hot` (`stages_sparse_hot` plus `final_stage_real_hot`) with
kernel `K`; otherwise it runs `stages_sparse_loop` and `final_stage_real_checked` in the exact mode. Afterwards only the real parts at `0..=NS` and `N - NS + 1 .. N` are valid.

| Argument | Type | Meaning |
|---|---|---|
| `NS` | const `usize` | Highest output index used, `NS < N / 4` |
| `K` | const `u8` | `MODE_I64` or `MODE_I64_NATIVE` (tests run both) |
| `self` | `SparseInverse<N>` | Consumed |

**Returns:** nothing; results are in `re` of the borrowed arrays.
**Errors:** none.
**Special concerns:** all other positions of `re`, and all of `im`, are undefined afterwards.
**Signature:** `fn run_kernel<const NS: usize, const K: u8>(mut self)`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `SparseInverse_put`, `fold_flags`.

### `fold_flags` [@ANCHOR: fixed_fft:fold_flags]

Fills the occupancy-flag levels above the input level for the sparse inverse. The block of stage `s` (`step = N >> s` residues) with residue `r` is nonzero
when either of its halves (residues `r` and `r + step` of the previous level) is; level `s` starts at bit `2N - 2 * step`. Large levels (`step >= 32`) are
folded a word at a time with OR, small ones bit by bit. `SparseInverse::run_kernel` calls it once before the stages.

| Argument | Type | Meaning |
|---|---|---|
| `N` | const `usize` | Transform size |
| `flags` | `&mut [u32; FLAG_WORDS]` | Bit set; input level already filled by `put`, higher levels filled here (`FLAG_WORDS = 2 * 1024 / 32`) |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** private; deterministic.
**Signature:** `fn fold_flags<const N: usize>(flags: &mut [u32; FLAG_WORDS])`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `stage_sparse`.

### `stage_sparse` [@ANCHOR: fixed_fft:stage_sparse]

One stage of the sparse inverse: only blocks whose flag is set are touched. A block whose upper half is all zero is a copy of its lower half (`block` with `hi_zero`);
one whose lower half is all zero gets that half cleared first and then takes the ordinary butterfly (rare, so it has no kernel of its own). Other blocks use
`block_inv_i64::<true>` in `MODE_I64`, otherwise `block`. It iterates the first `step` residues in bit-reversed order.

| Argument | Type | Meaning |
|---|---|---|
| `N`, `MODE` | const | Size and arithmetic mode |
| `re`, `im` | `&mut [i64; N]` | Transform arrays |
| `tw`, `bitrev` | slices | Tables |
| `flags` | `&[u32; FLAG_WORDS]` | Occupancy flags from `fold_flags` |
| `len` | `usize` | Block size of this stage |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`; never reads or writes a block whose flag is clear.
**Signature:** `fn stage_sparse<const N: usize, const MODE: u8>(re, im, tw, bitrev, flags, len)`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `stages_sparse_hot`.

### `stages_sparse_hot` [@ANCHOR: fixed_fft:stages_sparse_hot]

Runs every stage of the sparse inverse except the last (lengths 2 to 512, those under `N`) with the stage length a literal, by expanding `stage_sparse`.
The last stage is done separately by `final_stage_real`. Used by `sparse_inverse_hot` on the fast path where the value sum is under 2^39.

| Argument | Type | Meaning |
|---|---|---|
| `N`, `MODE` | const | Size and mode |
| `re`, `im` | `&mut [i64; N]` | Arrays holding the scattered bins |
| `tw`, `bitrev`, `flags` | slices | Tables and flags |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`.
**Signature:** `fn stages_sparse_hot<const N: usize, const MODE: u8>(re, im, tw, bitrev, flags)`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `stages_sparse_loop`.

### `stages_sparse_loop` [@ANCHOR: fixed_fft:stages_sparse_loop]

The compact form of `stages_sparse_hot`: a run-time loop doubling the stage length from 2 while it is under `N`, calling `stage_sparse`. It is
`#[inline(never)]` and is used in `MODE_CHECKED` (exact arithmetic) when the value-sum bound is at or above 2^39, a case not expected from real speech (unknown whether any test exercises it).

| Argument | Type | Meaning |
|---|---|---|
| `N`, `MODE` | const | Size and mode |
| `re`, `im` | `&mut [i64; N]` | Arrays |
| `tw`, `bitrev`, `flags` | slices | Tables and flags |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** no side effects beyond the arrays.
**Signature:** `fn stages_sparse_loop<const N: usize, const MODE: u8>(re, im, tw, bitrev, flags)`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `stages_sparse_hot`.

### `final_stage_real` [@ANCHOR: fixed_fft:final_stage_real]

The last stage of the inverse transform, computing only what the synthesis reads: the real parts of outputs `0..=NS` (lower half) and of
`N - NS + 1 .. N` (the upper half, indices `N/2 - NS + 1 .. N/2` of the upper block). Nothing else is written, and imaginary parts are never produced,
which saves about half the multiplies of the final stage. Uses `twiddle_real_inverse` for the real part of each product. Requires `NS < N / 4`.

| Argument | Type | Meaning |
|---|---|---|
| `N`, `NS`, `MODE` | const | Size, highest needed output, arithmetic mode |
| `re`, `im` | `&mut [i64; N]` | Arrays after the previous stage; `re` receives the outputs |
| `tw` | `&[(i32, i32)]` | Twiddle table |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`; all other entries are left as they were.
**Signature:** `fn final_stage_real<const N: usize, const NS: usize, const MODE: u8>(re, im, tw)`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `twiddle_real_inverse`.

### `twiddle_real_inverse` [@ANCHOR: fixed_fft:twiddle_real_inverse]

Computes the real part of `(wr + j wi) * (br + j bi)` rounded back to Q23, for the inverse direction (`wi = -wif`), in the given mode. It exists for
`final_stage_real`, which needs only real outputs, so the imaginary product is never formed. The result equals the real part from the generic `bf`
in the same mode.

| Argument | Type | Meaning |
|---|---|---|
| `MODE` | const `u8` | Arithmetic mode |
| `(wr, wif)` | `(i32, i32)` | Table twiddle, Q23 |
| `br`, `bi` | `i64` | Complex operand, Q23 |

**Returns:** `i64`, the rounded real part, Q23.
**Errors:** none.
**Special concerns:** `#[inline(always)]`; pure.
**Signature:** `fn twiddle_real_inverse<const MODE: u8>((wr, wif): (i32, i32), br: i64, bi: i64) -> i64`
**See also:** test `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs`; `final_stage_real`.

### `i32_twiddle_scaled` [@ANCHOR: fixed_fft:i32_twiddle_scaled]

The 32-bit-core twiddle multiply of the `MODE_I32` butterfly. It gives the same integers as `i32_twiddle_plain`, but pre-scales the twiddle by `2^8` and the operand by 2, so
the rounded Q23 result is the high word of a 64-bit sum plus `2^31`: a signed 32x32 to 64 multiply (`mul` and `mulh`) with no cross-word shift. `bf` calls it when the
target has no native 64-bit multiplier.

| Argument | Type | Meaning |
|---|---|---|
| `wr`, `wi` | `i32` | Twiddle, strictly under `2^23` in magnitude, Q23 |
| `yr`, `yi` | `i32` | Operand, magnitude under `2^29`, Q23 |

**Returns:** `(i32, i32)`, real and imaginary parts of `w * y`, rounded to Q23.
**Errors:** none; the bounds are guaranteed by `mode_for_sum` and `twiddles_below_unity`.
**Special concerns:** `#[inline(always)]`.
**Signature:** `fn i32_twiddle_scaled(wr: i32, wi: i32, yr: i32, yi: i32) -> (i32, i32)`
**See also:** test `i32_twiddle_kernels_agree_bit_for_bit`; `bf`, `twiddles_below_unity`.

### `narrow_twiddles` [@ANCHOR: fixed_fft:narrow_twiddles]

A `const fn` that narrows a twiddle table from `i64` pairs to `i32` pairs at compile time. Every entry is at most `2^23` in magnitude, so the narrowing
is exact; the `i64` source tables stay as the checked-in, regenerated-and-diffed reference data, and the run-time table is half the size. A value that does not fit
fails the compile.

| Argument | Type | Meaning |
|---|---|---|
| `M` | const `usize` | Table length |
| `src` | `&[(i64, i64); M]` | Reference table `(wr, wif)`, Q23 |

**Returns:** `[(i32, i32); M]`.
**Errors:** a compile-time assertion failure if any entry does not fit `i32`.
**Special concerns:** const-evaluated; no run-time cost.
**Signature:** `const fn narrow_twiddles<const M: usize>(src: &[(i64, i64); M]) -> [(i32, i32); M]`
**See also:** test `const_table_checks_accept_the_real_tables_and_reject_broken_ones`; `twiddles_below_unity`, `quadrant_symmetric`.

### `quadrant_symmetric` [@ANCHOR: fixed_fft:quadrant_symmetric]

A `const fn` predicate: is the table's second quadrant its first rotated by a quarter turn, `w[N/4 + m] == -i * w[m]`, i.e. `(wr, wif)` becomes `(wif, -wr)`, exactly as
integers? It is true of the decoder's tables and not of the pitch estimator's. `block_inv_i64::<true>` relies on it to multiply by a first-quadrant twiddle after
an exact quarter-turn rotation of the data, which is cheaper. Evaluated at compile time to vet the tables.

| Argument | Type | Meaning |
|---|---|---|
| `t` | `&[(i32, i32); M]` | Twiddle table `(wr, wif)`, Q23, half the transform size long |

**Returns:** `bool`, true when the symmetry holds for every `m`.
**Errors:** none.
**Special concerns:** const-evaluated.
**Signature:** `const fn quadrant_symmetric<const M: usize>(t: &[(i32, i32); M]) -> bool`
**See also:** test `const_table_checks_accept_the_real_tables_and_reject_broken_ones`; `block_inv_i64`.

### `twiddles_below_unity` [@ANCHOR: fixed_fft:twiddles_below_unity]

A `const fn` predicate: every entry other than the first (exactly `1`) and the quarter turn (exactly `-j`), which the butterflies never multiply by, is strictly under
`2^23` in magnitude in both components. That is what lets the 32-bit butterfly pre-scale a twiddle by `2^8` inside an `i32` (see `i32_twiddle_scaled`). Used in compile-time
assertions on the real tables.

| Argument | Type | Meaning |
|---|---|---|
| `t` | `&[(i32, i32); M]` | Twiddle table, Q23 |

**Returns:** `bool`, true when the bound holds.
**Errors:** none.
**Special concerns:** const-evaluated.
**Signature:** `const fn twiddles_below_unity<const M: usize>(t: &[(i32, i32); M]) -> bool`
**See also:** test `const_table_checks_accept_the_real_tables_and_reject_broken_ones`; `narrow_twiddles`, `bf`.

*(Reference: `src/codec2_3200/fixed_fft.rs`)*

## Codec2 fixed-point internals anchored in slice 9 (LPC, envelope phase, overlap-add, LSP table) and the timing autocorrelation profile

### `levinson_durbin_q23_from_integer_r` [@ANCHOR: ham_codec2:codec2_3200_lpc_levinson_durbin_q23_from_integer_r]

The integer-only Levinson-Durbin recursion: from the autocorrelation `R[0..=LPC_ORD]` (integers) it returns the Q8.23 predictor coefficients, with no `f32` anywhere, so it builds without floating point (`no_std`). It normalizes `R`
(`r0_normalize_fixed`) and runs the fixed core. A first-order autocorrelation gives exactly `[1, -rho, 0, ...]` and an all-zero input gives the identity filter. `levinson_durbin_fixed_from_integer_r` wraps it and adds an `f32` view.

| Argument | Type | Meaning |
|---|---|---|
| `r_q` | `&[i64; LPC_ORD + 1]` | Autocorrelation values, integer |

**Returns:** `[i64; LPC_ORD + 1]`, coefficients in Q8.23 (`a[0]` is 1.0).
**Errors:** none; the core records whether a clamp fired internally but this function discards that flag.
**Special concerns:** pure; called by the integer encoder.
**Signature:** `pub fn levinson_durbin_q23_from_integer_r(r_q: &[i64; LPC_ORD + 1]) -> [i64; LPC_ORD + 1]`
**See also:** tests in `src/codec2_3200/lpc.rs` and `encoder_fixed.rs`; `levinson_durbin_fixed_from_integer_r`.

### `cheb_poly_eval_q29` [@ANCHOR: ham_codec2:codec2_3200_lpc_cheb_poly_eval_q29]

Evaluates the degree-5 Chebyshev-form polynomial used in line-spectral-pair root finding, with `x` already in Q2.29. The coefficients are Q8.23; each Chebyshev term `T_i` is kept in Q2.29 and each product is
`(coef * T) >> 29` through a transient `i64`, so every stored value stays `i32`. It agrees in sign with the plain float evaluation over a dense sweep of real captured coefficients.

| Argument | Type | Meaning |
|---|---|---|
| `coef_q` | `&[i32; 6]` | Polynomial coefficients, Q8.23 |
| `x_q` | `i32` | Evaluation point in [-1, 1], Q2.29 |

**Returns:** `i32`, the polynomial value, Q8.23.
**Errors:** none; the formats were validated to cover the measured coefficient range (maximum 77.17).
**Special concerns:** private; hot in the root search (about 200 evaluations per bracketing sweep).
**Signature:** `fn cheb_poly_eval_q29(coef_q: &[i32; 6], x_q: i32) -> i32`
**See also:** test in `src/codec2_3200/lpc.rs`; `find_next_root_q29`.

### `sample_filter_phase_with` [@ANCHOR: ham_codec2:codec2_3200_envelope_sample_filter_phase_with]

The phase-sampling step of the sample-filter phase: for each harmonic `m = 1..=L` it takes the conjugate of the spectrum bin nearest `m * wo` (`b = round(m * k_q23)`, limited to `FFT_ENC/2 - 1`), where `bin` is a closure reading
the transform output. Production passes the transform scratch directly so the full spectrum array is never built; the test-only `sample_filter_phase_fixed` passes an array.

| Argument | Type | Meaning |
|---|---|---|
| `bin` | `impl Fn(usize) -> ComplexQ23` | Spectrum accessor by bin index |
| `model` | `&ModelFixed` | Harmonic count `l` and the Q23 bin spacing `k_q23` |

**Returns:** `[ComplexQ23; MAX_AMP + 1]`, index 0 zero, `h[m]` for harmonics 1 to `l`.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn sample_filter_phase_with(bin: impl Fn(usize) -> ComplexQ23, model: &ModelFixed) -> [ComplexQ23; MAX_AMP + 1]`
**See also:** test in `src/codec2_3200/envelope.rs`; `prepare_subframe_fixed`.

### `SynthesisStateFixed::prepare_subframe_fixed` [@ANCHOR: ham_codec2:codec2_3200_synthesis_SynthesisStateFixed_prepare_subframe_fixed]

The first half of `synthesize_subframe_fixed`: it fills the harmonic phases (`model.phi`) with `synthesize_phase_fixed` and applies `postfilter_fixed` to the amplitudes (`model.a`), advancing the phase, noise-estimate and
random-number state. Everything the 16 kHz spectral bridge reads from the model comes from here; the inverse transform and overlap-add are not needed for it (the 16 kHz decode used to run them and discard the samples).

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut ModelFixed` | Decoded model; `phi` and `a` are updated |
| `h` | `&[ComplexQ23; MAX_AMP + 1]` | Phase samples from `sample_filter_phase_with` |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `#[inline(always)]`, `pub(crate)`; mutates the excitation phase, background estimate and RNG in the synthesis state, so it is called exactly once per sub-frame.
**Signature:** `pub(crate) fn prepare_subframe_fixed(&mut self, model: &mut ModelFixed, h: &[ComplexQ23; MAX_AMP + 1])`
**See also:** test in `src/codec2_3200/mod.rs` (bit-exact match with the reference decoder); `overlap_add_subframe`.

### `overlap_add_subframe` [@ANCHOR: ham_codec2:codec2_3200_synthesis_overlap_add_subframe]

The rate-independent tail of one synthesis sub-frame, generic over transform size `N`, samples per sub-frame `NS` and buffer `SF = 2 * NS`. It slides the overlap-add buffer by one sub-frame, adds the windowed real inverse-transform output
(`re[N - NS + 1 ..]` into the first `NS - 1` entries, `re[..= NS]` from entry `NS - 1` on) with `mul_q23`, applies `ear_protection_fixed` to the first `NS` samples and rounds them from Q23 to 16-bit PCM, clamped to +-32767.

| Argument | Type | Meaning |
|---|---|---|
| `sn` | `&mut [i64; SF]` | Overlap-add buffer, Q23; updated |
| `re` | `&[i64; N]` | Real inverse-transform output (valid at the indices `SparseInverse` computes) |
| `window` | `&[i64; SF]` | Synthesis window, Q23 |

**Returns:** `[i16; NS]` PCM samples.
**Errors:** a compile-time assertion requires `SF == 2 * NS` and `NS < N / 4`.
**Special concerns:** `pub(crate)`; stateful buffer; ear protection attenuates a whole frame when any sample exceeds the limit.
**Signature:** `pub(crate) fn overlap_add_subframe<const N: usize, const NS: usize, const SF: usize>(sn, re, window) -> [i16; NS]`
**See also:** test in `src/codec2_3200/mod.rs`; `fixed_fft:SparseInverse_run_kernel`.

### `lsp_cb_q23` [@ANCHOR: ham_codec2:codec2_1600_lsp_quantiser_lsp_cb_q23]

A `const fn` that builds the codec2 1600 LSP codebook's per-dimension `(start_hz, step_hz)` pairs in Q23 for the static `LSP_CB_Q23`. Every start and step is a whole number of hertz, so the conversion is an exact left shift by 23. A test
checks the table against `f32_to_q_exact_round`.

| Argument | Type | Meaning |
|---|---|---|
| none | | Reads the `LSP_CB` table of `LPC_ORD` entries |

**Returns:** `[(i64, i64); LPC_ORD]`, `(start, step)` per LSP dimension.
**Errors:** none.
**Special concerns:** compile-time evaluated.
**Signature:** `const fn lsp_cb_q23() -> [(i64, i64); super::LPC_ORD]`
**See also:** test `fixed_tables_match_the_computed_values`; the Codec2 1600 LSP quantiser entries.

## Codec2 1600 test-side reference helpers anchored in slice 11

### `FloatBoundaryEncoderFixed::encode` [@ANCHOR: ham_codec2:codec2_1600_FloatBoundaryEncoderFixed_encode]

The 1600 bit/s encoder as it was before it went integer end to end: the same analysis, but pitch, energy and line spectral pairs cross `f32` boundaries into the float quantisers. It is kept only to measure how the integer encoder differs. `encode` consumes four
10 ms sub-frames of speech, runs pitch and voicing analysis on each, analyses LSPs and energy twice (quantising only the second pass's LSPs), and packs a 1600 frame.

| Argument | Type | Meaning |
|---|---|---|
| `speech` | `&[i16; SAMPLES_PER_FRAME]` | One 40 ms frame of 8 kHz speech |

**Returns:** `[u8; BYTES_PER_FRAME]`, the packed frame.
**Errors:** none.
**Special concerns:** test-only; stateful (sample window, pitch and voicing state).
**Signature:** `pub fn encode(&mut self, speech: &[i16; SAMPLES_PER_FRAME]) -> [u8; BYTES_PER_FRAME]`
**See also:** the test comparing it with the integer encoder (a frame can differ by a quantiser step; the count is recorded and bounded).

### `analyse_lsps_and_energy_float_boundary` [@ANCHOR: ham_codec2:codec2_1600_analyse_lsps_and_energy_float_boundary]

The fixed-point sibling of `analyse_lsps_and_energy`: windowing, autocorrelation, white-noise correction, Levinson-Durbin, energy, bandwidth expansion and LSP conversion, returning float LSPs and energy. It was factored out because the 1600 encoder runs
it twice per 40 ms frame. On failure of the LSP conversion it falls back to `fallback_lsp`.

| Argument | Type | Meaning |
|---|---|---|
| `sn` | `&[i16; M_PITCH]` | Speech window |
| `window_fixed` | `&[i32; M_PITCH]` | Analysis window |

**Returns:** `([f32; LPC_ORD], f32)`: the LSPs and the frame energy.
**Errors:** none; a failed conversion uses the fallback.
**Special concerns:** test-only; pure.
**Signature:** `fn analyse_lsps_and_energy_float_boundary(sn: &[i16; M_PITCH], window_fixed: &[i32; M_PITCH]) -> ([f32; LPC_ORD], f32)`
**See also:** test in `src/codec2_1600/mod.rs`; `FloatBoundaryEncoderFixed::encode`.

### `decode_and_compare_to_reference` [@ANCHOR: ham_codec2:codec2_1600_decode_and_compare_to_reference]

Decodes a captured 1600 bit/s bitstream fixture with the crate's `Decoder` and compares its PCM with the real reference decoder's captured output for the same stream. It returns the Pearson correlation (shape agreement) and the RMS ratio (scale agreement; correlation alone is scale-invariant and would miss
a gain bug). Two tests require the correlation to be high and the ratio near one.

| Argument | Type | Meaning |
|---|---|---|
| `bits_path` | `&str` | Path of the bitstream fixture |
| `pcm_path` | `&str` | Path of the reference decoder's PCM (little-endian `i16`) |

**Returns:** `(f64, f64)`: (correlation, RMS ratio).
**Errors:** panics if a file cannot be read, has fewer than 150 frames, or the frame counts of the two files disagree.
**Special concerns:** test-only; reads files, no network.
**Signature:** `fn decode_and_compare_to_reference(bits_path: &str, pcm_path: &str) -> (f64, f64)`
**See also:** the two tests citing it in `src/codec2_1600/mod.rs`.

## Codec2 3200 synthesis (float and fixed)

### `SynthesisState::synthesize_subframe` [@ANCHOR: SynthesisState::synthesize_subframe]

Synthesizes one `N_SAMP`-sample (10 ms) sub-frame from `model` (amplitudes and the pitch already filled in by the envelope stage) and `aw`, the LPC synthesis filter's spectrum. It samples the filter's phase response (`sample_filter_phase`), sets the harmonic phases (`synthesize_phase`), applies the
`postfilter`, slides the overlap-add buffer, places each harmonic `phi * a` at bin `round(l * wo / (2 pi / FFT_ENC))`, mirrors the spectrum to be Hermitian, runs a 512-point inverse FFT (scaled by `FFT_ENC` to keep an unnormalized convention), overlap-adds under the Parzen window, applies `ear_protection` and clamps to 16-bit PCM.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut Model` | Decoded model; `phi` is overwritten with the harmonic phases and the postfilter may change them |
| `aw` | `&[Complex32]` | LPC synthesis filter spectrum for this sub-frame |

**Returns:** `[i16; N_SAMP]` PCM samples.
**Errors:** none.
**Special concerns:** stateful (overlap-add buffer, excitation phase, background estimate, RNG seeded `0xC0FFEE`); sub-frames must be synthesized in order; a fixed-size stack buffer is used for real-time decode.
**Signature:** `pub fn synthesize_subframe(&mut self, model: &mut Model, aw: &[Complex32]) -> [i16; N_SAMP]`
**See also:** test in `src/codec2_3200/mod.rs`; `SynthesisStateFixed::synthesize_subframe_fixed`.

### `synthesize_phase` [@ANCHOR: ham_codec2:synthesize_phase]

Advances the voiced-excitation phase track by one frame (`ex_phase += wo * N_SAMP`, wrapped to one turn) and sets each harmonic's phase through the LPC synthesis filter's phase `h`. Voiced harmonics phase-lock to one tracked fundamental phase (`phi0 * m`, a zero-order-hold pitch model); unvoiced harmonics get an independent random phase from `next_rand`.
The result is stored as a unit vector in `model.phi[m]`, with a `1e-12` floor on the magnitude.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut Model` | Uses `wo`, `l`, `voiced`; writes `phi[1..=l]` |
| `h` | `&[Complex32; MAX_AMP + 1]` | Filter phase samples from `sample_filter_phase` |
| `ex_phase` | `&mut f32` | Tracked excitation phase, radians |
| `rng` | `&mut u32` | Random state (xorshift) |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** private, `std` only; mutates the phase and RNG state.
**Signature:** `fn synthesize_phase(model: &mut Model, h, ex_phase: &mut f32, rng: &mut u32)`
**See also:** test in `src/codec2_3200/mod.rs`; `synthesize_phase_fixed`.

### `postfilter` [@ANCHOR: ham_codec2:postfilter]

Randomizes the phase of harmonics that are quiet relative to the tracked background-noise level during voiced frames (making them sound noise-like, closer to real speech's mixed excitation), and tracks that background level from unvoiced frames' average energy. The decision logic lives in `postfilter_step`;
this wrapper updates the background estimate and gives each flagged harmonic a random phase from `next_rand`.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut Model` | Reads `voiced`, `l`, `a`; may write `phi` |
| `bg_est` | `&mut f32` | Background level estimate, dB; updated |
| `rng` | `&mut u32` | Random state |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** private, `std` only; stateful. The log-domain look-ups use `fixed_point::log2_lut` and `exp2_lut`.
**Signature:** `fn postfilter(model: &mut Model, bg_est: &mut f32, rng: &mut u32)`
**See also:** test in `src/codec2_3200/mod.rs`; `postfilter_fixed`.

### `ear_protection` [@ANCHOR: ham_codec2:ear_protection]

Attenuates a whole frame by the square of the overshoot when any sample exceeds 30000 (`gain = 1 / (max_abs / 30000)^2`), as a defensive measure against bit-error-induced amplitude spikes reaching ears or speakers. It is not a normal-operation limiter: frames at or below 30000 are untouched.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&mut [f32]` | One sub-frame of output samples; scaled in place |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `pub(crate)`, `std` only; also used by the spectral bridge.
**Signature:** `pub(crate) fn ear_protection(samples: &mut [f32])`
**See also:** test in `src/codec2_3200/mod.rs`; `ear_protection_fixed`.

### `SynthesisStateFixed::synthesize_subframe_fixed` [@ANCHOR: SynthesisStateFixed::synthesize_subframe_fixed]

The fixed-point `synthesize_subframe`, integer end to end. It calls `prepare_subframe_fixed` (phases and postfilter), puts each harmonic `phi * a` into a `SparseInverse` at bin `round(l * k_q23)` (limited to `FFT_ENC/2 - 1`), runs the sparse inverse transform for the `N_SAMP` outputs the overlap-add reads, and finishes with `overlap_add_subframe`, which windows, adds, applies `ear_protection_fixed` and rounds to PCM.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut ModelFixed` | From `envelope::compute_harmonic_amplitudes_fixed`; `phi` and `a` updated |
| `h` | `&[ComplexQ23; MAX_AMP + 1]` | Phase samples |

**Returns:** `[i16; N_SAMP]`.
**Errors:** none.
**Special concerns:** `pub(crate)`; stateful (overlap buffer, phase, background estimate, RNG, transform scratch lent from `FftScratch`).
**Signature:** `pub(crate) fn synthesize_subframe_fixed(&mut self, model: &mut ModelFixed, h: &[ComplexQ23; MAX_AMP + 1]) -> [i16; N_SAMP]`
**See also:** test in `src/codec2_3200/mod.rs` (bit-exact match with the reference decoder); `SynthesisState::synthesize_subframe`.

### `synthesize_phase_fixed` [@ANCHOR: ham_codec2:synthesize_phase_fixed]

The fixed-point `synthesize_phase`: `h` and `model.phi` are `ComplexQ23`, and the excitation phase and random angles are `u32` turns (one turn is 2^32), so the wrap is free. Voiced harmonics use `sin_cos_q23` of the wrapped fractional angle times `m`, unvoiced a random angle from `next_rand_fixed`. The unit-vector normalization uses
`exp2(-0.5 log2(mag_sq))` for `1/|a|` rather than a square-root primitive.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut ModelFixed` | Writes `phi[1..=l]` |
| `h` | `&[ComplexQ23; MAX_AMP + 1]` | Filter phase samples |
| `ex_phase_q32` | `&mut u32` | Excitation phase in turns |
| `rng` | `&mut u32` | Random state |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** private; stateful.
**Signature:** `fn synthesize_phase_fixed(model, h, ex_phase_q32, rng)`
**See also:** test in `src/codec2_3200/mod.rs`; `synthesize_phase`.

### `postfilter_fixed` [@ANCHOR: ham_codec2:postfilter_fixed]

The fixed-point `postfilter`: it calls `postfilter_step_fixed` for the new background estimate and the per-harmonic decisions, stores the estimate, and during voiced frames replaces the phase of each flagged harmonic with `sin_cos_q23(next_rand_fixed(rng))`.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut ModelFixed` | Reads `voiced`, `l`, `a`; may write `phi` |
| `bg_est` | `&mut i64` | Background level, Q23 dB; updated |
| `rng` | `&mut u32` | Random state |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** private; stateful; `postfilter_step_fixed` guards `l == 0` (not reachable through any real decode path).
**Signature:** `fn postfilter_fixed(model: &mut ModelFixed, bg_est: &mut i64, rng: &mut u32)`
**See also:** test in `src/codec2_3200/mod.rs`; `postfilter`.

### `ear_protection_fixed` [@ANCHOR: ham_codec2:ear_protection_fixed]

The fixed-point `ear_protection`: when the largest absolute sample exceeds the Q23 threshold `SYNTH_EAR_PROTECTION_THRESH_Q23`, every sample is multiplied by `(thresh / max_abs)^2`, computed with one exact `i128` division rather than a log2/exp2 round trip. This path exists only to bound amplitude, so it avoids look-up-table interpolation error.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&mut [i64]` | Sub-frame samples, Q23; scaled in place |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** `pub(crate)`; frames at or under the threshold are unchanged.
**Signature:** `pub(crate) fn ear_protection_fixed(samples: &mut [i64])`
**See also:** test in `src/codec2_3200/mod.rs`; `overlap_add_subframe`.

### `fft_fixed` [@ANCHOR: ham_codec2:fft_fixed]

The in-place radix-2 decimation-in-time FFT of exactly `N` points in Q23 integers, used at 512 points (8 kHz decoder) and 1024 (spectral bridge); each size has its own monomorphised copy with its own tables. `forward` true matches `rustfft`'s forward transform, false the unnormalized inverse. There is no per-stage rescaling: `i64`/`i128` headroom exceeds the real dynamic range.
It permutes to bit-reversed order, picks the arithmetic mode from the input's value sum (`mode_for_sum`) and runs the dense stage loop. It is compiled only for tests (`#[cfg(test)]`) as the dense reference: production code uses the sparse transforms (`fft_fixed_sparse_prefix`, `pitch_fft_512`, `SparseInverse`), which are bit-identical to it.

| Argument | Type | Meaning |
|---|---|---|
| `re`, `im` | `&mut [i64; N]` | Real and imaginary parts, Q23, in natural order; replaced by the transform |
| `forward` | `bool` | Direction |

**Returns:** nothing.
**Errors:** requires `Size<N>: FftTables` (a size with a bit-reversal and twiddle table); a size without tables does not compile.
**Special concerns:** pure; test oracle.
**Signature:** `pub(crate) fn fft_fixed<const N: usize>(re: &mut [i64; N], im: &mut [i64; N], forward: bool)`
**See also:** test `optimized_fft_is_bit_identical_to_the_textbook_i128_loop` in `src/codec2_3200/fixed_fft.rs`; the `fixed_fft` kernel entries.

*(Reference: `src/codec2_3200/synthesis.rs`; `src/codec2_3200/fixed_fft.rs`)*

## Codec2 3200 spectral bridge

### `make_synthesis_window_sb` [@ANCHOR: ham_codec2:make_synthesis_window_sb]

Builds the overlap-add synthesis window for the doubled frame size: a trapezoid of length `SAMPLES_PER_FRAME_SB` that ramps linearly from 0 to 1 across `2 * TW_SB` samples centered on `N_SAMP_SB / 2`, stays at 1.0, and ramps back to 0 centered on `3 * N_SAMP_SB / 2`. `SpectralBridgeState` computes it once at construction. It is the doubled-rate analog of the base `make_synthesis_window`.

| Argument | Type | Meaning |
|---|---|---|
| none | | |

**Returns:** `[f32; SAMPLES_PER_FRAME_SB]`.
**Errors:** none.
**Special concerns:** `pub(crate)`, `std` only; pure.
**Signature:** `pub(crate) fn make_synthesis_window_sb() -> [f32; SAMPLES_PER_FRAME_SB]`
**See also:** test in `src/codec2_3200/spectral_bridge.rs`; `SpectralBridgeState::synthesize_subframe_sb`.

### `SpectralBridgeState::synthesize_subframe_sb` [@ANCHOR: SpectralBridgeState::synthesize_subframe_sb]

Synthesizes one 10 ms sub-frame (`N_SAMP_SB` samples) at `SAMPLE_RATE_SB` from the already-decoded base `model` (unchanged, the same object the normal 8 kHz decode produced). It extends the amplitudes above the base band with `extrapolate_amplitudes` (voiced frames only; skipped when `enabled` is false) and calls `synthesize_extended`, which uses the original harmonics as decoded and its own tracked excitation phase for the extension.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&Model` | Base decoded model, not modified |

**Returns:** `[i16; N_SAMP_SB]`.
**Errors:** none.
**Special concerns:** stateful (overlap buffer, phase, its own RNG seed `0x5B_1D6E`, never shared with the base synthesis, so the 8 kHz output is unchanged); `enabled` false gives the plain base spectrum.
**Signature:** `pub fn synthesize_subframe_sb(&mut self, model: &Model) -> [i16; N_SAMP_SB]`
**See also:** test in `src/codec2_3200/spectral_bridge.rs`; `synthesize_subframe_sb_from_envelope`.

## Codec2 3200 integer encoder boundaries

The 3200 bit-per-second encoder (`encoder_fixed.rs`) runs from samples to transmitted indices in integer
arithmetic with no floating point; the float entry points (`encode_energy`, `nlp_fixed`, `lpc_energy_fixed`,
`encode_lsps_delta_scalar_fixed`) remain for the other codec modes and the tests, and delegate to the
integer cores below.

- `nlp_fixed_bin` is the pitch estimator proper. It squares the new samples, notches out DC, decimates,
  applies a Hann window, transforms, and searches the power spectrum for the strongest bin between the
  minimum and maximum pitch. It returns the winning FFT bin (fundamental = `bin * 3.125` Hz) rather than a
  frequency, then checks sub-multiples of the peak. Only the 129 bins that can be read are computed.
  *(Reference: `src/codec2_3200/nlp.rs` -> `[@ANCHOR: nlp_fixed_bin]`)*
- `fft_fixed_sparse_prefix` is the same transform as `fft_fixed` for an input whose only nonzero entries are
  the first few real samples (`re[i] = input[i]`, `im` zero). The output is bit-identical, but the input is
  scattered straight to bit-reversed positions and butterfly blocks that only see known zeros are skipped or
  reduced to copies, so neither array needs clearing first.
  *(Reference: `src/codec2_3200/fixed_fft.rs` -> `[@ANCHOR: fft_fixed_sparse_prefix]`)*
- `lpc_energy_q23` is the frame energy, the sum of `a[i] * r[i]` over the linear prediction coefficients and
  autocorrelation, in Q23 with each product truncated by a right shift back to Q23 before summing.
  *(Reference: `src/codec2_3200/lpc.rs` -> `[@ANCHOR: lpc_energy_q23]`)*
- `encode_energy_q23` maps that linear energy to the transmitted energy index: `10 log10` via an integer
  base-2 logarithm, then the same uniform `E_BITS`-level quantiser over the decibel range as `encode_energy`,
  round to nearest and clamped. It can differ from the float quantiser only for energies within about 1e-5 dB
  of a quantiser boundary.
  *(Reference: `src/codec2_3200/quantise.rs` -> `[@ANCHOR: encode_energy_q23]`)*
- `acos_lut_q23` returns `acos(x)` for `x` in Q23 (clamped to `[-1, 1]`) as Q23 radians, by a table lookup
  with linear interpolation on `|x|`, reflecting negative `x` as `pi - acos(|x|)`.
  *(Reference: `src/codec2_3200/lpc.rs` -> `[@ANCHOR: acos_lut_q23]`)*
- `find_next_root_q29` finds the next root of one of the two Chebyshev-form line spectral polynomials: a
  0.01-step grid search downward from a start value in Q29, then six bisections once the sign changes. It
  returns `None` when no root remains. `lpc_to_lsp_q23` runs it alternately on the two polynomials, converts
  each root to Q23, and takes `acos_lut_q23` of it, giving the ten line spectral pair angles in Q23
  radians, or `None` if any root is not found.
  *(Reference: `src/codec2_3200/lpc.rs` -> `[@ANCHOR: find_next_root_q29]`, `[@ANCHOR: lpc_to_lsp_q23]`)*
- `encode_lsps_delta_scalar_q23` quantises those angles: each is converted to Hz in Q16, differenced against
  the previous quantised value (the first is not), snapped to the nearest level of that dimension's table, and
  the quantised value is accumulated for the next difference.
  *(Reference: `src/codec2_3200/quantise.rs` -> `[@ANCHOR: encode_lsps_delta_scalar_q23]`)*

