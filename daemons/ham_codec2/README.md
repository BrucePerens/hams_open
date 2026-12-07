# ham_codec2

Independent Rust port of Codec2 3200 and 1600 bit/s (LGPL-2.1-only). Internals of the port follow.

# Internals

## RTTY correlators

### `TrigTables::new` [@ANCHOR: TrigTables::new]

Precomputes cosine and sine values for the MARK and SPACE tones at window-relative sample offsets 0 up to `capacity`. The phase
always counts from the window's first sample, so one set of tables serves a window starting anywhere in the stream. Built once per
decoder (or once per whole-buffer call) because recomputing trigonometry per window was the dominant cost.

| Argument | Type | Meaning |
|---|---|---|
| `mark_hz`, `space_hz` | `f64` | Tone frequencies in Hz. |
| `sample_rate` | `u32` | Sample rate in Hz. |
| `capacity` | `usize` | Number of sample offsets to precompute; it is the longest window the tables can serve. |

**Returns:** A `TrigTables` holding four `Vec<f64>` of length `capacity` (`cos_mark`, `sin_mark`, `cos_space`, `sin_space`).

**Errors:** None. Memory is 4 x 8 x `capacity` bytes.

**Special concerns:** Immutable after construction, so it can be shared between threads for reading. No I/O.

**Signature:** `fn new(mark_hz: f64, space_hz: f64, sample_rate: u32, capacity: usize) -> Self`

**See also:** `TrigBank::new_with_offsets`; test `round_trips_a_real_cq_call_through_letters_and_figures_shifts`.

### `TrigBank::new` [@ANCHOR: TrigBank::new]

The bank over the standard nine offsets, -40 to +40 Hz in 10 Hz steps (`AFC_OFFSETS_HZ`). The spacing keeps the worst residual
mistuning after snapping to the nearest candidate at 5 Hz, well inside the roughly 20 Hz the sensitivity harness measured as still
clean, while covering typical manual-tuning error and transmitter drift. Used by `rtty_demodulate` and `RttyDecoder::new`.

| Argument | Type | Meaning |
|---|---|---|
| `mark_hz` | `f64` | Nominal MARK frequency in Hz. |
| `sample_rate` | `u32` | Sample rate in Hz. |
| `capacity` | `usize` | Table length in samples (at least the stop-bit window length). |

**Returns:** A `TrigBank` of nine tables.

**Errors:** None.

**Special concerns:** Nine tables of four vectors each, so memory is 9 x 4 x 8 x `capacity` bytes; build it once, not per window.

**Signature:** `fn new(mark_hz: f64, sample_rate: u32, capacity: usize) -> Self`

**See also:** `TrigBank::new_with_offsets`; test `rtty_decoder_tracks_a_real_off_air_frequency_offset`.

## RTTY edge detection and scan

### `ScanState::new` [@ANCHOR: ScanState::new]

Creates the scan state a decoder carries between `feed()` calls: position zero, letters shift, a zero count of consecutive
non-digit figures characters (the evidence counter for the unshift-on-space heuristic), and the given initial locked-offset index.
`ScanState::default()` uses the middle entry of the nine-offset list (0 Hz).

| Argument | Type | Meaning |
|---|---|---|
| `locked_offset_idx` | `usize` | Index into the decoder's offset list; purely informational, it reports which offset last decoded a character and never narrows the search. |

**Returns:** A `ScanState { pos, current_figs, figs_non_digit_run, locked_offset_idx }`.

**Errors:** None. An index outside the bank's offset list would be a caller bug.

**Special concerns:** Owned by one decoder; `rtty_scan` mutates it in place, so it needs `&mut` access and is not shared between threads.

**Signature:** `fn new(locked_offset_idx: usize) -> Self`

**See also:** `rtty_scan`; test `fixed_decoder_char_yield_vs_mismatch` (a one-table bank starts at index 0).

## AMBE (TIA-102.BABA) float codec internals: bit handling, pitch, voicing, quantization and synthesis

### Pitch analysis (section 5.1)

#### `PitchAnalysisFrame::new` [@ANCHOR: PitchAnalysisFrame::new]

Prepares everything the pitch error function needs once per frame: the 301 lowpassed samples around `center`, their energy windowed with the Annex B window, the sum of the window's fourth powers, and the autocorrelation table `r(t)` of the doubly windowed signal for integer lags 0 to 151 (Eq. 7; terms that fall outside the window vanish because the window is zero there). The three results are stored in the frame and reused for all 203 candidate periods.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[f64]` | The raw speech buffer; needs 160 samples of margin on each side of `center` (150 for the window plus 10 for the filter). |
| `center` | `usize` | Index of the frame's centre sample in `raw`. |

**Returns:** a `PitchAnalysisFrame { energy, r_table, w4_sum }`. **Errors:** panics from `lowpass_filtered_sample` if the margin is missing. **Special concerns:** public constructor, no shared state; the frame is read-only afterwards, so it can be shared across threads. The cost is about 301 * 152 multiply-adds, paid once per frame. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `pub fn new(raw: &[f64], center: usize) -> Self`. **See also:** `PitchAnalysisFrame::error_function`, `PitchAnalysisFrame::r`; test `periodic_pulse_train` (`ambe/float/tia_102_baba/pitch.rs`).

### Pitch refinement (section 5.1.5)

#### `RefinementFrame::new` [@ANCHOR: RefinementFrame::new]

Computes the frame's spectrum `S_w(m)` (Eq. 29) once per frame: the 256-point DFT of the 221 speech samples around `center`, each multiplied by the pitch refinement window, for bins `m = -127..=128`. All later refinement and voicing work reads this spectrum through `sw_at`. A direct 256-point sum with a precomputed twiddle table is used, about 221 * 256 complex multiply-adds.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[f64]` | The raw speech buffer; needs 110 samples of margin on both sides of `center`. |
| `center` | `usize` | Index of the frame's centre sample in `raw`. |

**Returns:** a `RefinementFrame` holding the 256 complex bins. **Errors:** panics (index out of range) if `raw` lacks the 110-sample margin on either side. **Special concerns:** public constructor, no shared state; the result is read-only so it may be shared by threads. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch_refinement.rs`. **Signature:** `pub fn new(raw: &[f64], center: usize) -> Self`. **See also:** `RefinementFrame::sw_at`, `refinement_error`, `voicing_measure`; test `harmonic_signal` (`ambe/float/tia_102_baba/pitch_refinement.rs`).

### Speech synthesis (section 11)

#### `NoiseState::new` [@ANCHOR: NoiseState::new]

Creates the deterministic noise generator of the unvoiced half and of the voiced phase randomisation (Eq. 117, `u(n+1) = (171 u(n) + 11213) mod 53125`, starting at `u(-105) = 3147`). It builds the generator's window of 209 values, `u(-104)..u(104)`, by stepping the recurrence 209 times.

| Argument | Type | Meaning |
|---|---|---|
| (none) | | |

**Returns:** a `NoiseState` holding the last value and the 209-value window. **Errors:** none. **Special concerns:** public constructor; the noise is deterministic, so two decoders given the same frames produce the same audio. No I/O. Not for any security purpose.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn new() -> Self`. **See also:** `NoiseState::step`, `NoiseState::at`; test `advance_noise_matches_a_hand_computed_sequence_from_the_real_seed` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

## Codec2 1600 decoder LSP (line spectral pair, a way of representing the speech filter) post-processing

### `check_lsp_order` [@ANCHOR: check_lsp_order]

Forces ascending order after dequantisation: whenever an adjacent pair is out of order it swaps them and pushes the pair
apart by 0.1 rad (the lower slot becomes `old_upper - 0.1`, the upper slot `old_lower + 0.1`). The scan restarts after a
swap in the same quirky way the reference does (the restart lands on index 2, not 1), reproduced on purpose rather than
"fixed", so the output matches the reference decoder bit for bit. Called by the 1600 float decoder on freshly dequantised LSPs.
Present only with the `std` feature.

```rust
pub fn check_lsp_order(lsp: &mut [f32; LPC_ORD]) -> usize
```

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&mut [f32; 10]` | LSPs in radians, edited in place. Any values, including NaN, are accepted. |

**Returns:** the number of swaps made (0 means the vector was already ascending and is untouched).

**Errors:** none; it never panics.

**Special concerns:** pure and synchronous, no locks, no I/O, nothing keys a transmitter. The restart loop has no explicit
iteration cap; an adversarial probe (200,000 random vectors plus reversed, sawtooth and all-equal patterns) found at most
129 iterations and 37 swaps for 10 entries, and a test guards against a regression into an infinite loop with a 2 second
wall-clock budget.

**Signature:** see the block above.

**See also:** `check_lsp_order_fixed`; tests `check_lsp_order_fixes_a_single_out_of_order_pair`,
`check_lsp_order_leaves_an_already_ordered_vector_unchanged`,
`check_lsp_order_terminates_promptly_on_the_worst_case_fully_reversed_input`.

### `check_lsp_order_fixed` [@ANCHOR: check_lsp_order_fixed]

The same logic as `check_lsp_order` on `i64` Q23 angles, including the same restart-at-index-2 behaviour, with the 0.1 rad
nudge as the constant 838861 (`SWAP_NUDGE_Q23`, the value `f32_to_q_exact_round` gives for 0.1; a test checks it). Always
compiled (no `std` needed), so it serves the no-FPU decoder.

```rust
pub fn check_lsp_order_fixed(lsp: &mut [i64; LPC_ORD]) -> usize
```

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&mut [i64; 10]` | LSPs in Q23 radians, edited in place. |

**Returns:** the number of swaps.

**Errors:** none in release builds. The nudge adds or subtracts from `i64` values; inputs near the `i64` limits are
unrealistic (LSPs are below pi, about 2.6e7 in Q23) and are not checked.

**Special concerns:** pure, no allocation, no I/O, no transmitter involvement.

**Signature:** see the block above.

**See also:** `check_lsp_order`; test `check_lsp_order_fixed_matches_the_float_version_on_an_out_of_order_pair`.

### `bw_expand_lsps` [@ANCHOR: bw_expand_lsps]

Enforces a minimum gap between neighbouring LSPs in one upward pass: gaps at indexes 1 to 3 are widened to `min_sep_low`
Hz and gaps at indexes 4 to 9 to `min_sep_high` Hz (the decoder passes 50 and 100, the reference decoder's values),
converting Hz to radians with `pi/4000`. Widening is done by raising `lsp[i]` to `lsp[i-1] + gap`; because the pass walks
upward, a raised entry that crowds its successor is repaired in the same pass. Without it, two LSPs that collapse together
make the synthesis filter nearly unstable. Present only with the `std` feature.

```rust
pub fn bw_expand_lsps(lsp: &mut [f32; LPC_ORD], min_sep_low: f32, min_sep_high: f32)
```

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&mut [f32; 10]` | Ascending LSPs in radians, edited in place; index 0 is never changed. |
| `min_sep_low` | `f32` | Minimum gap in Hz for indexes 1 to 3 (decoder: 50). |
| `min_sep_high` | `f32` | Minimum gap in Hz for indexes 4 to 9 (decoder: 100). |

**Returns:** nothing. **Errors:** none; never panics.

**Special concerns:** pure, no I/O, no locks. It assumes `check_lsp_order` ran first; on an unordered vector the result is
still deterministic but not meaningful. It can push the last LSP above pi; the decoder tolerates that.

**Signature:** see the block above.

**See also:** `bw_expand_lsps_fixed`; test `bw_expand_lsps_separates_two_lsps_that_start_too_close`.

### `bw_expand_lsps_fixed` [@ANCHOR: bw_expand_lsps_fixed]

The Q23 twin of `bw_expand_lsps`: the margins arrive already in Q23 radians, from `min_sep_low_q23()` and
`min_sep_high_q23()` (329420 and 658840, the Q23 values of `50 * pi/4000` and `100 * pi/4000`; a test checks them against
`f32_to_q_exact_round`). Called by `DecoderFixed::decode` and `DecoderFixed::decode_16k_fixed` with the same margins.

```rust
pub fn bw_expand_lsps_fixed(lsp: &mut [i64; LPC_ORD], min_sep_low_q23: i64, min_sep_high_q23: i64)
```

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&mut [i64; 10]` | Ascending LSPs in Q23 radians, edited in place. |
| `min_sep_low_q23` | `i64` | Minimum gap, Q23 radians, for indexes 1 to 3. |
| `min_sep_high_q23` | `i64` | Minimum gap, Q23 radians, for indexes 4 to 9. |

**Returns:** nothing. **Errors:** none.

**Special concerns:** pure integer code, no allocation, no I/O, no transmitter involvement.

**Signature:** see the block above.

**See also:** `bw_expand_lsps`; test `bw_expand_lsps_fixed_matches_the_float_version`.

### `interpolate_lsp_ver2` [@ANCHOR: interpolate_lsp_ver2]

Blends the previous frame's last LSPs with the new ones element by element, `(1 - w) * prev + w * next`. The 1600 decoder
uses weights 0.25, 0.5 and 0.75 for sub-frames 0 to 2 (and the new frame itself for sub-frame 3), because LSPs arrive once
per 40 ms but synthesis runs every 10 ms; the 3200 decoder's `interpolate_lsp` is the fixed 0.5 case. Present only with
the `std` feature.

```rust
pub fn interpolate_lsp_ver2(prev: &[f32; LPC_ORD], next: &[f32; LPC_ORD], weight: f32) -> [f32; LPC_ORD]
```

| Argument | Type | Meaning |
|---|---|---|
| `prev` | `&[f32; 10]` | Previous frame's LSPs, radians. |
| `next` | `&[f32; 10]` | Current frame's LSPs, radians. |
| `weight` | `f32` | Weight of `next`, normally 0.0 to 1.0; not clamped, so values outside extrapolate. |

**Returns:** a new array; the inputs are not modified. **Errors:** none.

**Special concerns:** pure, no I/O, no locks; the arrays are tiny and live on the stack. Interpolating between two ordered
vectors with a weight in 0 to 1 yields an ordered vector, so no re-check is needed.

**Signature:** see the block above.

**See also:** `interpolate_lsp_ver2_fixed`; test `interpolate_lsp_ver2_at_weight_zero_and_one_returns_the_endpoints`.

### `interpolate_lsp_ver2_fixed` [@ANCHOR: interpolate_lsp_ver2_fixed]

Restricts the weight to `quarters` of 1, 2 or 3 (0.25, 0.5, 0.75; debug-asserted), so the blend is
`((4 - q) * prev + q * next + 2) >> 2`: exact integer arithmetic with a single round-to-nearest shift and no division. It is
the only interpolation the integer decoders ever need.

```rust
pub fn interpolate_lsp_ver2_fixed(prev: &[i64; LPC_ORD], next: &[i64; LPC_ORD], quarters: i64) -> [i64; LPC_ORD]
```

| Argument | Type | Meaning |
|---|---|---|
| `prev` | `&[i64; 10]` | Previous frame's LSPs, Q23 radians. |
| `next` | `&[i64; 10]` | Current frame's LSPs, Q23 radians. |
| `quarters` | `i64` | Weight of `next` in quarters: 1, 2 or 3. |

**Returns:** a new Q23 array. **Errors:** in debug builds a `quarters` outside 1 to 3 panics (`debug_assert`); in release it
computes the formula anyway.

**Special concerns:** pure, no I/O, no transmitter involvement.

**Signature:** see the block above.

**See also:** `interpolate_lsp_ver2`; test `interpolate_lsp_ver2_fixed_matches_the_float_version_at_all_three_real_weights`.

## Codec2 1600 scalar LSP quantiser

### `lsp_bits` [@ANCHOR: lsp_bits]

The bit width of dimension `i`: 4 for dimensions 0 to 6, 3 for 7 and 8, 2 for 9 (36 bits total); the frame packer uses it
for the LSP field widths, so the packed 64-bit frame and the codebook sizes cannot disagree.

```rust
pub fn lsp_bits(i: usize) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `i` | `usize` | LSP dimension, 0 to 9. |

**Returns:** the width in bits (the codebook's `log2m`). **Errors:** `i >= 10` panics (array index).

**Special concerns:** pure, const-table lookup.

**Signature:** see the block above.

**See also:** test `lsp_bits_sums_to_36_total_bits`; `encode_lsps_scalar`.

### `quantise_dim` [@ANCHOR: quantise_dim]

Maps one target frequency in Hz to the nearest level of one dimension: round `(target - start) / step` and clamp into
`0..levels`. Because every real table is evenly spaced this equals the reference's linear scan for a one-dimensional
codebook, without the O(levels) search. Private; `std` only; called by `encode_lsps_scalar`.

```rust
fn quantise_dim(dim: &LspDim, target_hz: f32) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `dim` | `&LspDim` | The dimension's `start_hz`, `step_hz`, `levels`. |
| `target_hz` | `f32` | Frequency to quantise, Hz; out-of-range values clamp to the first or last level. |

**Returns:** the codebook index, `0..levels`. **Errors:** none; a NaN input rounds to NaN and the clamp/cast gives index 0.

**Special concerns:** pure float; the integer path is `quantise_dim_fixed`.

**Signature:** see the block above.

**See also:** test `encode_then_decode_recovers_the_same_quantised_value_for_every_real_index`.

### `encode_lsps_scalar` [@ANCHOR: encode_lsps_scalar]

Converts ten LSPs from radians to Hz (`4000/pi`) and quantises each dimension independently with `quantise_dim`. The
1600 float encoder calls it once per 40 ms frame on the second analysis pass's LSPs. Present only with the `std` feature.

```rust
pub fn encode_lsps_scalar(lsp: &[f32; LPC_ORD]) -> [u32; LPC_ORD]
```

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&[f32; 10]` | Unquantised LSPs, radians, ascending. |

**Returns:** ten indexes, each below the dimension's level count (fit `lsp_bits(i)` bits). **Errors:** none; out-of-range
LSPs clamp.

**Special concerns:** pure; the quantiser is not vector or delta coded, so a bit error in one index affects only that
dimension.

**Signature:** see the block above.

**See also:** `decode_lsps_scalar`, `encode_lsps_scalar_fixed`; test
`encode_then_decode_recovers_the_same_quantised_value_for_every_real_index`.

### `decode_lsps_scalar` [@ANCHOR: decode_lsps_scalar]

The inverse of `encode_lsps_scalar`: `start + step * index` in Hz, converted back to radians with `pi/4000`. This is the
table any compliant decoder must reproduce, so it is a wire-format fact, not a design choice. Present only with the `std`
feature.

```rust
pub fn decode_lsps_scalar(indexes: &[u32; LPC_ORD]) -> [f32; LPC_ORD]
```

| Argument | Type | Meaning |
|---|---|---|
| `indexes` | `&[u32; 10]` | One index per dimension, as unpacked from the frame. |

**Returns:** ten LSPs in radians. **Errors:** none; an index at or above the level count is not checked and simply
extrapolates the table (the frame unpacker's field width already bounds it).

**Special concerns:** pure. Run `check_lsp_order` and `bw_expand_lsps` on the result.

**Signature:** see the block above.

**See also:** `decode_lsps_scalar_fixed`; tests `decode_matches_the_real_upstream_codebook_tables_at_specific_indices`,
`encode_then_decode_recovers_the_same_quantised_value_for_every_real_index`.

### `q_mul_q23` [@ANCHOR: q_mul_q23]

Multiplies two Q23 numbers in `i128` and shifts the product back to Q23 (arithmetic shift, so rounding toward minus
infinity). The fixed LSP encoder and decoder use it for the radian/Hz conversions. Private to `lsp_quantiser.rs`.

```rust
fn q_mul_q23(a: i64, b: i64) -> i64
```

| Argument | Type | Meaning |
|---|---|---|
| `a`, `b` | `i64` | Q23 operands. |

**Returns:** `(a * b) >> 23` as `i64`; the intermediate cannot overflow, the final cast truncates only if the result
exceeds `i64`, which the callers' ranges never reach. **Errors:** none.

**Special concerns:** pure, no float.

**Signature:** see the block above.

**See also:** `encode_lsps_scalar_fixed`, `decode_lsps_scalar_fixed`; test
`decode_lsps_scalar_fixed_matches_the_float_version_for_every_real_index`.

### `encode_lsps_scalar_fixed` [@ANCHOR: encode_lsps_scalar_fixed]

The integer encoder: each Q23 radian angle goes to Q23 Hz with `q_mul_q23` and the constant `4000/pi` (10680707072), then
through the integer nearest-level search `quantise_dim_fixed` (round-half-up division, clamped to `0..levels`, with
differences at or below zero giving index 0). No `f32` is touched, so it runs on cores without an FPU.

```rust
pub fn encode_lsps_scalar_fixed(lsp_q23: &[i64; LPC_ORD]) -> [u32; LPC_ORD]
```

| Argument | Type | Meaning |
|---|---|---|
| `lsp_q23` | `&[i64; 10]` | Unquantised LSPs, Q23 radians. |

**Returns:** ten codebook indexes. **Errors:** none; out-of-range values clamp.

**Special concerns:** pure, no allocation, no I/O, no transmitter involvement. Used by `codec2_1600::EncoderFixed::encode`.

**Signature:** see the block above.

**See also:** `encode_lsps_scalar`; test `encode_then_decode_recovers_the_same_quantised_value_for_every_real_index_fixed`.

### `decode_lsps_scalar_fixed` [@ANCHOR: decode_lsps_scalar_fixed]

Computes `start + step * index` in Q23 Hz (the table entries are whole Hz shifted left 23, built at compile time by
`lsp_cb_q23`) and converts to Q23 radians with `q_mul_q23` and `pi/4000` (6588 in Q23). It reads the same table as
`decode_lsps_scalar`, never touching `f32`.

```rust
pub fn decode_lsps_scalar_fixed(indexes: &[u32; LPC_ORD]) -> [i64; LPC_ORD]
```

| Argument | Type | Meaning |
|---|---|---|
| `indexes` | `&[u32; 10]` | One index per dimension. |

**Returns:** ten Q23 radian LSPs. **Errors:** none; indexes are not range-checked.

**Special concerns:** pure integer code; the result still needs `check_lsp_order_fixed` and `bw_expand_lsps_fixed`.

**Signature:** see the block above.

**See also:** `decode_lsps_scalar`; tests `decode_lsps_scalar_fixed_matches_the_float_version_for_every_real_index`,
`encode_then_decode_recovers_the_same_quantised_value_for_every_real_index_fixed`.

## Codec2 1600 encoder internals

### `analyse_lsps_and_energy` [@ANCHOR: analyse_lsps_and_energy]

One linear-prediction pass over the 320-sample history window: apply the analysis window, autocorrelate, apply the
white-noise correction, run Levinson-Durbin, measure the prediction energy on the uncorrected autocorrelation, expand
bandwidth with `bw_gamma`, and convert to LSPs (an evenly spaced fallback, `pi/10 * i`, if the root search fails). The
encoder runs it twice per frame but sends the LSPs of the second pass only; the first pass exists for its energy. The
energy is taken before bandwidth expansion because afterwards it can come out negative.

```rust
fn analyse_lsps_and_energy(sn: &[f32; M_PITCH], analysis_window: &[f32; M_PITCH]) -> ([f32; LPC_ORD], f32)
```

| Argument | Type | Meaning |
|---|---|---|
| `sn` | `&[f32; 320]` | History window, newest sample last. |
| `analysis_window` | `&[f32; 320]` | The analysis window, `window::make_analysis_window()`. |

**Returns:** `(lsp, e)`: ten LSPs in radians and the frame energy. **Errors:** none; a failed root search falls back to
the even LSPs. Present only with the `std` feature.

**Special concerns:** pure float computation, no allocation beyond the stack.

**Signature:** see the block above.

*(Reference: `src/codec2_1600/mod.rs`)*

**See also:** `analyse_lsps_and_energy_fixed`; test `encode_decode_round_trip_produces_finite_reasonably_scaled_audio`.

### `analyse_lsps_and_energy_fixed` [@ANCHOR: analyse_lsps_and_energy_fixed]

The integer version of the same pass, implemented by the function `analyse_energy_and_ak_fixed`: the analysis window (Q30)
times the samples is shifted down 7 bits into a `Q8.23`-style `i32` buffer, then integer autocorrelation, integer
white-noise correction and Levinson-Durbin, the energy before bandwidth expansion, then `apply_bw_gamma_fixed`. The LSP
root search is a separate step (`lpc::lpc_to_lsp_q23_from_integer_ak`), run by the caller on the second pass only.

```rust
fn analyse_energy_and_ak_fixed(sn: &[i16; M_PITCH]) -> (i64, [i64; LPC_ORD + 1])
```

| Argument | Type | Meaning |
|---|---|---|
| `sn` | `&[i16; 320]` | History window, newest sample last. |

**Returns:** `(e_q23, a_q23)`: the Q23 energy and the eleven bandwidth-expanded Q23 coefficients. **Errors:** none.

**Special concerns:** integer end to end, no allocation, no I/O.

**Signature:** see the block above.

*(Reference: `src/codec2_1600/mod.rs`)*

**See also:** `analyse_lsps_and_energy`; test `fixed_encode_decode_round_trip_produces_finite_reasonably_scaled_audio`.

### `codec2_1600:Encoder::shift_in` [@ANCHOR: codec2_1600:Encoder::shift_in]

Slides the float history window left by 80 samples and appends the next 80 new samples as `f32` (converted from `i16`);
it asserts the slice is exactly 80 samples long (`N_SAMP`) instead of silently truncating or padding, as a `zip` loop
would. Called four times per 40 ms frame (once per 10 ms sub-frame) from `Encoder::encode`.

```rust
fn shift_in(&mut self, new_samples: &[i16])
```

| Argument | Type | Meaning |
|---|---|---|
| `new_samples` | `&[i16]` | Exactly 80 new samples at 8000 Hz. |

**Returns:** nothing. **Errors:** a slice of any other length panics (`assert_eq!`); every current caller passes 80.

**Special concerns:** mutates `self.sn` in place; the encoder is single-owner and not `Sync`. Float, `std` only.

**Signature:** see the block above.

**See also:** `codec2_1600:EncoderFixed::shift_in`; test `encode_decode_round_trip_produces_finite_reasonably_scaled_audio`.

### `codec2_1600:EncoderFixed::shift_in` [@ANCHOR: codec2_1600:EncoderFixed::shift_in]

Does the same on the `i16` history (called four times per frame from `EncoderFixed::encode`): `copy_within` moves the newest 240 samples to the front, `copy_from_slice` writes the 80
new ones at the end. A wrong slice length panics through `copy_from_slice`.

```rust
fn shift_in(&mut self, new_samples: &[i16])
```

| Argument | Type | Meaning |
|---|---|---|
| `new_samples` | `&[i16]` | Exactly 80 new samples at 8000 Hz. |

**Returns:** nothing. **Errors:** length not 80 panics.

**Special concerns:** mutates the history in place; no allocation; the caller owns the encoder.

**Signature:** see the block above.

**See also:** `codec2_1600:Encoder::shift_in`; tests `fixed_shift_in_drops_the_oldest_samples_and_appends_the_new_ones_at_the_end`,
`fixed_shift_in_panics_on_a_wrong_length_slice`.

## Bit packing primitives (3200 and 1600)

### `gray_to_binary` [@ANCHOR: gray_to_binary]

Undoes a Gray code with five XOR-folds (shifts of 16, 8, 4, 2, 1); the encoding direction is `binary_to_gray`, `x ^ (x >> 1)`.
Round trips are checked over every value up to 10 bits and at 32-bit boundary and pattern values. Private; used by
`BitReader::read`.

```rust
fn gray_to_binary(g: u32) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `g` | `u32` | A Gray-coded value. |

**Returns:** the binary value. **Errors:** none; defined for all 32-bit inputs.

**Special concerns:** pure, constant time.

**Signature:** see the block above.

**See also:** tests `gray_code_round_trips_over_every_value_up_to_10_bits`,
`gray_code_round_trips_at_full_32_bit_boundary_and_pattern_values`.

### `BitWriter::write` [@ANCHOR: BitWriter::write]

Appends a field of `width` bits MSB-first into a zeroed byte buffer, Gray-coding it when the width is greater than one bit.
Bits are only OR-ed in, so a value that does not fit its width would corrupt neighbouring fields already in the same byte;
that is a debug-asserted precondition. A field may straddle byte boundaries.

```rust
pub fn write(&mut self, field: u32, width: u32)
```

| Argument | Type | Meaning |
|---|---|---|
| `field` | `u32` | The value, which must be below `1 << width` (width 32 is allowed). |
| `width` | `u32` | Number of bits, 1 to 32; 0 writes nothing. |

**Returns:** nothing; the writer's bit position advances by `width`. **Errors:** a field that does not fit panics in debug
builds (silently corrupts in release); writing past the end of the buffer panics on the slice index.

**Special concerns:** the buffer given to `BitWriter::new` must already be zeroed. Not thread-safe; owned by the packer.

**Signature:** see the block above.

**See also:** `BitReader::read`; test `bit_writer_reader_round_trip_arbitrary_field_widths`.

### `BitReader::read` [@ANCHOR: BitReader::read]

The reverse of `BitWriter::write`: gathers `width` bits MSB-first across byte boundaries and un-Grays fields wider than one
bit.

```rust
pub fn read(&mut self, width: u32) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `width` | `u32` | Number of bits, 1 to 32. |

**Returns:** the decoded field value; the reader's position advances by `width`. **Errors:** reading beyond the end of the
buffer panics (slice index); callers pass fixed-size frames.

**Special concerns:** no state besides the bit position; any bit pattern decodes to some value, so a corrupted frame is not
detected here.

**Signature:** see the block above.

**See also:** `BitWriter::write`; test `bit_writer_reader_round_trip_arbitrary_field_widths`.

## Codec2 3200 fixed-point encoder

### `encoder_fixed:shift_in` [@ANCHOR: encoder_fixed:shift_in]

Slides the `i16` pitch history left by one 10 ms step (`copy_within` of the newest 240 samples to the front) and appends
the 80 new samples at the end. `pub(super)`: `EncoderMbe` drives the same history through its inner `EncoderFixed`.
Called twice per 20 ms frame by `EncoderFixed::encode`.

```rust
pub(super) fn shift_in(&mut self, new_samples: &[i16])
```

| Argument | Type | Meaning |
|---|---|---|
| `new_samples` | `&[i16]` | Exactly 80 new samples at 8000 Hz. |

**Returns:** nothing. **Errors:** a wrong length panics (`copy_from_slice`).

**Special concerns:** mutates the history in place, no allocation, no I/O; single owner.

**Signature:** see the block above.

*(Reference: `src/codec2_3200/encoder_fixed.rs`)*

**See also:** test `shift_in_drops_the_oldest_samples_and_appends_the_new_ones_at_the_end`.

### `EncoderFixed::lpc_fields` [@ANCHOR: EncoderFixed::lpc_fields]

**Purpose.** The energy index and the ten line spectral pair indexes of the frame now in the encoder's history
buffer. It is the second half of `EncoderFixed::encode`, split out unchanged (bit for bit; the golden hash in
`tests/integration/codec2_3200_encoder_golden_hash.rs` pins it) so `EncoderMbe` can share it and differ only in pitch and
voicing.

```rust
pub(super) fn lpc_fields(&self) -> (u32, [u32; LPC_ORD])
```

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&EncoderFixed` | Read only: its 320-sample `sn` history, after the second `shift_in` of a 20 ms frame. |

**Returns.** `(e_index, lsp_indexes)`: the 5-bit energy quantizer index and the ten scalar LSP quantizer indexes,
ready for `bits::pack_frame`.

**Special concerns.** Pure, integer end to end, no allocation. Windows and correlates only `window::ANALYSIS_SPAN`.
Applies white noise correction (`R[0] * (1 + 1e-3)`) before Levinson-Durbin: without it the recursion divides by a
prediction error that can come arbitrarily close to zero on strongly predictable frames, and the coefficients diverge
(`apply_white_noise_correction_fixed`). The line spectral pairs come from that corrected predictor, and so does the
frame energy: the corrected predictor's error on the corrected autocorrelation. The decoder rebuilds a frame's level
from the energy times the transmitted envelope, so the two must belong to one model. Measured 2026-11-07 (decoded
loudness against the original, four Open Speech Repository sentences): -0.5 to -1.0 dB mean with this energy; -0.8 to
-1.5 dB with the corrected predictor on the uncorrected autocorrelation (used until then); -2.7 to -3.8 dB with the
uncorrected minimum error, which is what the Codec2 C encoder sends with its own, uncorrected envelope, and which was
briefly used here on 2026-11-07 until that measurement. So this energy index matches the C encoder's only on 34 to 64
percent of frames, by design (see hams_com `docs/reviews/M17_CODEC2_WOJCIECH_2026-11-06.md`).


**See also.** `analysis_span`, `EncoderMbe::encode`. Test: `encoder_mbe_marks_a_steady_vowel_voiced_and_keeps_the_fixed_encoders_envelope`.

## Codec2 3200 spectral pitch and voicing analysis (`src/codec2_3200/encoder_mbe.rs`)

### `EncoderMbe` [@ANCHOR: EncoderMbe]

**Purpose.** State of one encoding stream: one per voice transmission (an M17 over), created at its start, dropped
at its end.

```rust
pub struct EncoderMbe { core: EncoderFixed, analyser: MbeAnalyser }
```

| Field | Type | Meaning |
|---|---|---|
| `core` | `EncoderFixed` | The 320-sample `i16` history, the pitch estimator's state, and the integer LPC path. |
| `analyser` | `MbeAnalyser` | The analysis window and its spectrum, fixed after `new`. |

**Lifetime and concurrency.** Owned by one caller, `Send`, not shared; about 13 KB. Not reset between overs: make a
new one. Created by `EncoderMbe::new`, changed only by `EncoderMbe::encode`.

### `EncoderMbe::new` [@ANCHOR: EncoderMbe::new]

**Purpose.** A fresh encoder: silent history, pitch estimator at its initial state.

```rust
pub fn new() -> EncoderMbe
```

**Returns.** The encoder. **Special concerns.** Computes the window spectrum once (one 512-point FFT); no I/O, no
panics. `Default` does the same.

### `EncoderMbe::encode` [@ANCHOR: EncoderMbe::encode]

**Purpose.** Encodes one 20 ms frame of 8 kHz speech to one 8-byte Codec2 3200 frame.

```rust
pub fn encode(&mut self, speech: &[i16; SAMPLES_PER_FRAME]) -> [u8; BYTES_PER_FRAME]
```

| Argument | Type | Meaning |
|---|---|---|
| `speech` | `&[i16; 160]` | 20 ms of mono speech at 8000 samples per second, full scale +-32767, borrowed. |

**Returns.** The packed frame: voicing bit of the first 10 ms, voicing bit of the second, 7-bit pitch index (from the
second analysis), 5-bit energy index, 50 bits of line spectral pairs, in the standard Codec2 3200 layout (any
Codec2 3200 decoder decodes it).

**Special concerns.** Synchronous, CPU only (about 26 microseconds per frame on x86-64), no allocation besides two
small vectors per analysis, never panics on any input. Frames must be given in order; the encoder keeps 40 ms of
history, so a stream's first two frames see the silent start.

**Example.**

```rust
let mut enc = EncoderMbe::new();
for chunk in pcm.chunks_exact(SAMPLES_PER_FRAME) {
    frames.push(enc.encode(chunk.try_into().unwrap()));
}
```

**See also.** `EncoderMbe::analyse_half`, `EncoderFixed::lpc_fields`. Tests:
`encoder_mbe_voicing_and_pitch_agree_with_the_c_reference_on_real_speech`,
`encoder_mbe_bitstream_on_real_speech_and_noise_is_unchanged`.

### `EncoderMbe::analyse_half` [@ANCHOR: EncoderMbe::analyse_half]

**Purpose.** Shifts 10 ms (`half`, 80 samples) into the history, runs the integer pitch estimator for its 3.125 Hz bin,
and refines and classifies it with `MbeAnalyser::analyse`. Private; called twice per `encode`.

**Returns.** The `MbeFrame`. **Errors.** A `half` that is not 80 samples panics (in `shift_in`); `encode` always
passes 80.

### `MbeFrame` [@ANCHOR: MbeFrame]

**Purpose.** The result of one 10 ms analysis.

| Field | Type | Meaning |
|---|---|---|
| `wo` | `f32` | Fundamental in radians per sample (`2 pi f0 / 8000`), within `[2 pi / 160, 2 pi / 20]` (50 to 400 Hz). |
| `l` | `usize` | Harmonics below 4 kHz, `floor(pi / wo)`, one fewer if the last is within 5 percent of 4 kHz; at least 1. |
| `voiced` | `bool` | The voicing decision after the energy-ratio rules. |
| `snr_db` | `f32` | Harmonic-fit signal-to-error ratio below 1 kHz, dB, before those rules (diagnostic). |

`Copy`, created by `MbeAnalyser::analyse`, read by `EncoderMbe::encode`.

### `MbeAnalyser` [@ANCHOR: MbeAnalyser]

**Purpose.** What the analysis keeps between frames: nothing that changes.

| Field | Type | Meaning |
|---|---|---|
| `window` | `[f32; 320]` | `make_analysis_window()`: the 279-sample Hann window centred in the history. |
| `window_spectrum` | `[f32; 512]` | Real part of the window's 512-point spectrum with the window centred on time zero, rotated so index 256 is DC. The voicing fit places it on each harmonic. |

Immutable after `new`; shareable between threads by reference.

### `MbeAnalyser::new` [@ANCHOR: MbeAnalyser::new]

**Purpose.** Builds the analysis window (`window::make_analysis_window()`, the 279-sample Hann window centred in the 320-sample
history) and its spectrum. The window is laid out centred on time zero (its middle at index 0, its first half wrapped to the end
of a 512-point buffer) so its spectrum is real, transformed with one 512-point `microfft` complex FFT, and rotated so DC sits at
index 256; the real parts are kept as `window_spectrum`. `EncoderMbe::new` calls it once per stream, and `Default` does the same.

```rust
pub fn new() -> Self
```

**Returns.** The analyser, immutable from then on. **Errors.** None; no panics.

**Special concerns.** Pure CPU, about one FFT of work, no I/O, no allocation on the heap, no locks. Nothing about it keys a
transmitter; it feeds only the encoder's pitch and voicing decision.

**Signature.** See the block above.

**See also.** `MbeAnalyser`, `MbeAnalyser::spectrum`; test `window_spectrum_peaks_at_dc_in_the_middle_and_is_symmetric`.

### `MbeAnalyser::spectrum` [@ANCHOR: MbeAnalyser::spectrum]

**Purpose.** The 512-point spectrum `Sw` of the windowed history, the window's centre at time zero (its second half at
the start of the FFT input, its first half wrapped to the end), so harmonic phases are referred to the frame centre.

```rust
pub fn spectrum(&self, sn: &[i16; M_PITCH]) -> [Complex32; FFT_ENC]
```

| Argument | Type | Meaning |
|---|---|---|
| `sn` | `&[i16; 320]` | The encoder's 40 ms history, newest sample last. |

**Returns.** All 512 bins (the input is real, so bins above 256 mirror those below; the pitch search reads them).
Forward transform, no scaling. Pure.

### `MbeAnalyser::analyse` [@ANCHOR: MbeAnalyser::analyse]

**Purpose.** Pitch and voicing of the frame in `sn`.

```rust
pub fn analyse(&self, sn: &[i16; M_PITCH], f0_hz: f32) -> MbeFrame
```

| Argument | Type | Meaning |
|---|---|---|
| `sn` | `&[i16; 320]` | History, as for `spectrum`. |
| `f0_hz` | `f32` | Starting pitch in Hz (the estimator's); clamped to 50 to 400 Hz first, so any value is accepted. |

**Returns.** The `MbeFrame`: `refine_pitch`, then `harmonic_count`, `harmonic_amplitudes`, `harmonic_fit_snr_db`
against `VOICING_SNR_DB` (6 dB), then `apply_energy_ratio_rules`. Pure, no panics.

### Constants [@ANCHOR: mbe_voicing_constants]

| Name | Value | Meaning |
|---|---|---|
| `VOICING_SNR_DB` | `6.0` | Harmonic-fit signal-to-error ratio (dB, below 1 kHz) above which a frame is voiced. |
| `NLP_BIN_HZ` | `3.125` | Width of the pitch estimator's bin, `8000 / (512 * 5)` Hz; turns its bin into a starting `f0`. |

### `mbe_bin_of` [@ANCHOR: mbe_bin_of]

**Purpose.** Converts an angular frequency to a position in the encoder's 512-point spectrum, as a real number, so each
caller chooses its own rounding (round to nearest in `harmonic_sum` and `harmonic_amplitudes`, ceiling in
`harmonic_fit_snr_db`). The source function is named `bin_of` and is private.

```rust
fn bin_of(x: f32) -> f32
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `f32` | Angular frequency in radians per sample (`2 pi f / 8000`). |

**Returns.** `x * 512 / (2 pi)`: bin 256 is 4 kHz. Negative or huge inputs give correspondingly negative or huge values; the
callers bound them.

**Errors.** None. **Special concerns.** Pure, no state.

**See also.** `mbe_harmonic_sum`, `mbe_harmonic_amplitudes`, `mbe_harmonic_fit_snr_db`; test
`pitch_refinement_lands_on_the_true_fundamental_from_a_coarse_start`.

### `mbe_harmonic_count` [@ANCHOR: mbe_harmonic_count]

**Purpose.** How many harmonics of a fundamental fit below 4 kHz, the `L` of the Codec2 model, with a guard against rounding
at the band edge. Called by `MbeAnalyser::analyse` after the pitch is refined.

```rust
pub fn harmonic_count(wo: f32) -> usize
```

| Argument | Type | Meaning |
|---|---|---|
| `wo` | `f32` | Fundamental in radians per sample, greater than 0 (the analysis clamps it to 50 to 400 Hz first). |

**Returns.** `floor(pi / wo)`, minus one when that is more than 1 and `l * wo >= 0.95 pi` (the last harmonic is within 5
percent of 4 kHz), and never less than 1.

**Errors.** None, but `wo` of 0 or less is outside the contract: division by zero gives infinity, which casts to the largest
`usize`. **Special concerns.** Pure.

**See also.** `MbeFrame`; test `pitch_refinement_lands_on_the_true_fundamental_from_a_coarse_start`.

### `mbe_harmonic_sum` [@ANCHOR: mbe_harmonic_sum]

**Purpose.** The score the pitch search maximises: the spectral power at the harmonic bins of a candidate fundamental. The
private function is `harmonic_sum`; `refine_pitch` calls it about 50 times per analysis.

```rust
fn harmonic_sum(sw: &[Complex32; FFT_ENC], wo: f32, l: usize) -> f32
```

| Argument | Type | Meaning |
|---|---|---|
| `sw` | `&[Complex32; 512]` | The frame's spectrum from `MbeAnalyser::spectrum`. |
| `wo` | `f32` | Candidate fundamental, radians per sample. |
| `l` | `usize` | Number of harmonics to add, `1..=l`. |

**Returns.** The sum over `m` in `1..=l` of `|sw[round(bin_of(m * wo))]|^2`; a bin at or past index 512 adds nothing (checked
with `get`, so it cannot panic).

**Errors.** None. **Special concerns.** Pure, allocation free, `O(l)`.

**See also.** `mbe_refine_pitch`, `mbe_bin_of`; test `pitch_refinement_lands_on_the_true_fundamental_from_a_coarse_start`.

### `mbe_refine_pitch` [@ANCHOR: mbe_refine_pitch]

**Purpose.** Corrects the pitch estimator's coarse fundamental to the one whose harmonics collect the most power.

```rust
pub fn refine_pitch(sw: &[Complex32; FFT_ENC], wo: f32) -> f32
```

| Argument | Type | Meaning |
|---|---|---|
| `sw` | `&[Complex32; 512]` | The frame's spectrum (`MbeAnalyser::spectrum`). |
| `wo` | `f32` | Starting fundamental, radians per sample, > 0. |

**Returns.** The refined fundamental, clamped to `[2 pi / 160, 2 pi / 20]`. Two passes over the pitch period
`P = 2 pi / wo`: `P - 5 .. P + 5` samples in steps of 1, then `+-1` around the winner in steps of 0.25; each candidate
is scored by `harmonic_sum` with the harmonic count of the pass's starting pitch; the first maximum wins. Pure; about
50 candidate scorings per call. It can move the pitch by at most 6 samples of period, so it does not correct an octave
error of the estimator.

### `mbe_harmonic_amplitudes` [@ANCHOR: mbe_harmonic_amplitudes]

`pub fn harmonic_amplitudes(sw, wo, l) -> Vec<f32>`: index `m` in `1..=l` holds the square root of the power in
harmonic `m`'s band, bins `round((m - 1/2) wo)` up to but not including `round((m + 1/2) wo)` (bins of `bin_of`);
index 0 is 0. Length `l + 1`. Pure.

### `mbe_harmonic_fit_snr_db` [@ANCHOR: mbe_harmonic_fit_snr_db]

**Purpose.** How voiced the frame is: how well a sum of harmonics explains its spectrum below 1 kHz.

```rust
pub fn harmonic_fit_snr_db(sw: &[Complex32; FFT_ENC], window_spectrum: &[f32; FFT_ENC], wo: f32, l: usize, amps: &[f32]) -> f32
```

| Argument | Type | Meaning |
|---|---|---|
| `sw` | `&[Complex32; 512]` | The frame's spectrum. |
| `window_spectrum` | `&[f32; 512]` | `MbeAnalyser`'s, DC at index 256. |
| `wo`, `l` | `f32`, `usize` | Refined fundamental and harmonic count. |
| `amps` | `&[f32]` | `harmonic_amplitudes`' output, length at least `l + 1`. |

**Returns.** `10 log10(signal / error)` in dB: the signal is the power of the harmonics below 1 kHz
(`floor(l * 1000 / 4000)` of them); for each, the bins from `ceil((h - 1/2) wo)` to `ceil((h + 1/2) wo)` are fitted by
the window spectrum centred on harmonic `h` times the least-squares complex gain, and the error is the power the fit
leaves. Both have `1e-4` added, so the result is finite. Pure. **Errors.** `amps` shorter than `l + 1` panics.

### `mbe_apply_energy_ratio_rules` [@ANCHOR: mbe_apply_energy_ratio_rules]

`pub fn apply_energy_ratio_rules(voiced: bool, wo: f32, l: usize, amps: &[f32]) -> bool`: corrects the fit's decision
with the ratio of harmonic power below 2 kHz to power from 2 kHz up, in dB. An unvoiced frame becomes voiced above
10 dB (low-passed speech the fit missed); a voiced frame becomes unvoiced below -10 dB (sibilants), or below -4 dB when
`wo` is 60 Hz or lower (a pitch locked on low-frequency noise). Pure; `amps` shorter than `l + 1` panics.

## Spectral envelope (decoder)

### `lpc_spectrum` [@ANCHOR: lpc_spectrum]

Computes the frequency response of the LPC filter `A(z)` by zero-padding the eleven coefficients into a 512-point buffer, running a forward complex FFT (`microfft`) and returning the first 257 bins (0 to 4 kHz at 8 kHz sampling). It is the starting point of the postfilter and of the phase sampling; it is called twice per frame, once for the filter and once for its bandwidth-expanded copy.

| Argument | Type | Meaning |
|---|---|---|
| `ak` | `&[f32; 11]` | LPC coefficients `a[0..=10]`, with `a[0] = 1`. |

**Returns:** `[Complex32; 257]`, the spectrum of `A`. **Errors:** none. **Special concerns:** Pure computation: no I/O, no locks, no transmit side effects. The FFT allocates nothing on the heap (fixed-size arrays).

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `fn lpc_spectrum(ak: &[f32; LPC_ORD + 1]) -> [Complex32; SPEC_BINS]`. **See also:** `compute_harmonic_amplitudes`; test `model_fixed_new_does_not_panic_at_wo_zero_and_matches_model_new` (`codec2_3200/envelope.rs`).

### `lpc_spectrum_fixed` [@ANCHOR: lpc_spectrum_fixed]

The Q23 fixed-point version of `lpc_spectrum`: it runs the sparse-prefix forward FFT (only the first 11 inputs are non-zero, so the first stages are shortened) and leaves the 512-point result in the shared scratch buffers `scratch.re` and `scratch.im`; the first 257 bins are the spectrum.

| Argument | Type | Meaning |
|---|---|---|
| `ak_q23` | `&[i64; 11]` | LPC coefficients in Q23 (`a[0]` is 1.0 = 2^23). |
| `scratch` | `&mut FftScratch` | Shared work buffers; overwritten with the spectrum. |

**Returns:** nothing; the result is in `scratch`. **Errors:** none. **Special concerns:** private; uses no heap and no locks, but overwrites the shared scratch, so the caller must read the result before the next FFT call (`compute_harmonic_amplitudes_fixed` does). No I/O. No transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `fn lpc_spectrum_fixed(ak_q23: &[i64; LPC_ORD + 1], scratch: &mut FftScratch)`. **See also:** `lpc_spectrum`, `compute_harmonic_amplitudes_fixed`; test `model_fixed_new_does_not_panic_at_wo_zero_and_matches_model_new` (`codec2_3200/envelope.rs`).

### `compute_harmonic_amplitudes` [@ANCHOR: compute_harmonic_amplitudes]

Sets the amplitude of every harmonic of the model from the LPC filter and the frame energy. It computes the power spectra `|A|^2` of the filter and of its bandwidth-expanded copy (coefficients scaled by `gamma^i`, gamma 0.5), derives a gain that keeps the postfiltered energy equal to the frame energy, and sets each harmonic's amplitude as the square root of the postfilter-weighted power over the bins around it (bins `(m - 1/2) wo` to `(m + 1/2) wo`, with 1.96 times weight below 1 kHz), times the gain. It also returns the complex spectrum so the synthesis can read the filter's phase.

| Argument | Type | Meaning |
|---|---|---|
| `ak` | `&[f32; 11]` | LPC coefficients. |
| `e` | `f32` | Frame energy supplied by the caller. |
| `model` | `&mut Model` | The harmonic model: `wo` and `l` are read, `a[1..=l]` are written. |

**Returns:** `[Complex32; 257]`, the LPC filter spectrum (for `sample_filter_phase`). **Errors:** none; a flat or zero filter gives small but finite amplitudes because 1e-6 is added to each power bin. **Special concerns:** public; mutates `model.a`. No I/O or locks. The cost is two 512-point FFTs plus about 256 square roots and powers per frame. No transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `pub fn compute_harmonic_amplitudes(ak: &[f32; LPC_ORD + 1], e: f32, model: &mut Model) -> [Complex32; SPEC_BINS]`. **See also:** `lpc_spectrum`, `sample_filter_phase`, `apply_first_harmonic_correction`; test `model_fixed_new_does_not_panic_at_wo_zero_and_matches_model_new` (`codec2_3200/envelope.rs`).

### `compute_harmonic_amplitudes_fixed` [@ANCHOR: compute_harmonic_amplitudes_fixed]

The Q23 fixed-point version of `compute_harmonic_amplitudes`. It replaces square roots and powers with `log2_q23` and `exp2_q23`, computes the per-bin postfilter weight once and reuses it for both the gain and every harmonic band, and obtains the gain with one exact 128-bit division. The postfilter exponent, the boost below 1 kHz (`boost_ratio_q23`, applied below `BOOST_BIN_THRESHOLD`) and the bin positions use integer constants. It also samples the filter phase from the spectrum before the scratch is reused and returns it.

| Argument | Type | Meaning |
|---|---|---|
| `ak_q23` | `&[i64; 11]` | LPC coefficients in Q23. |
| `e_q23` | `i64` | Frame energy in Q23. |
| `model` | `&mut ModelFixed` | Harmonic model; `l` and the bin constant `k_q23` are read, `a[1..=l]` written. |
| `scratch` | `&mut FftScratch` | Shared FFT work buffers, overwritten. |

**Returns:** `[ComplexQ23; MAX_AMP + 1]`, the sampled synthesis filter phase for harmonics 1 to `l`. **Errors:** none; a non-positive harmonic power gives amplitude 0. **Special concerns:** `pub(crate)`; mutates `model.a` and the scratch. No heap, locks or I/O. It is the bit-exact integer twin used on targets without floating point; tests compare it with the float version. No transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `pub(crate) fn compute_harmonic_amplitudes_fixed(ak_q23: &[i64; LPC_ORD + 1], e_q23: i64, model: &mut ModelFixed, scratch: &mut FftScratch) -> [ComplexQ23; MAX_AMP + 1]`. **See also:** `compute_harmonic_amplitudes`, `log2_q23`, `exp2_q23`; test `model_fixed_new_does_not_panic_at_wo_zero_and_matches_model_new` (`codec2_3200/envelope.rs`).

### `apply_first_harmonic_correction` [@ANCHOR: apply_first_harmonic_correction]

Multiplies the first harmonic's amplitude by 0.032 when the pitch is below 150 Hz (`wo < pi * 150 / 4000`), because LPC overestimates the fundamental of low voices.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut Model` | The harmonic model; `a[1]` is scaled in place when `wo` is below the threshold. |

**Returns:** nothing. **Errors:** none. **Special concerns:** public; mutates `model`. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `pub fn apply_first_harmonic_correction(model: &mut Model)`. **See also:** `compute_harmonic_amplitudes`; test `compute_harmonic_amplitudes_fixed_matches_the_float_version_on_real_captured_data` (`codec2_3200/envelope.rs`).

### `apply_first_harmonic_correction_fixed` [@ANCHOR: apply_first_harmonic_correction_fixed]

The Q23 version of the first-harmonic correction: the same comparison against a Q23 pitch threshold and the same 0.032 scaling, done as a rounded 128-bit multiply and shift so the result matches the float version to within rounding.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&mut ModelFixed` | The fixed-point model; `a[1]` is scaled in place. |

**Returns:** nothing. **Errors:** none. **Special concerns:** `pub(crate)`; mutates `model`. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `pub(crate) fn apply_first_harmonic_correction_fixed(model: &mut ModelFixed)`. **See also:** `apply_first_harmonic_correction`; test `compute_harmonic_amplitudes_fixed_matches_the_float_version_on_real_captured_data` (`codec2_3200/envelope.rs`).

### `sample_filter_phase` [@ANCHOR: sample_filter_phase]

Returns, for each harmonic `m` from 1 to `model.l`, the conjugate of the LPC spectrum at the bin nearest `m * wo` (clamped to the last usable bin): the synthesis filter's phase, which is opposite to the analysis filter's. The decoder uses it to set the phase of each harmonic.

| Argument | Type | Meaning |
|---|---|---|
| `aw` | `&[Complex32]` | The LPC spectrum from `compute_harmonic_amplitudes` (at least 256 bins). |
| `model` | `&Model` | Supplies `wo` and `l`. |

**Returns:** `[Complex32; MAX_AMP + 1]`; index 0 and indexes above `l` stay zero. **Errors:** none; it indexes `aw` up to bin 255. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `pub fn sample_filter_phase(aw: &[Complex32], model: &Model) -> [Complex32; MAX_AMP + 1]`. **See also:** `compute_harmonic_amplitudes`; test `apply_first_harmonic_correction_fixed_matches_the_float_version_on_both_sides_of_the_threshold` (`codec2_3200/envelope.rs`).

### `sample_filter_phase_fixed` [@ANCHOR: sample_filter_phase_fixed]

A test-only wrapper (`#[cfg(test)]`) that applies the production phase-sampling step to a full spectrum array, so tests can drive it with a spectrum they build. Production reads the transform scratch directly through `sample_filter_phase_with`.

| Argument | Type | Meaning |
|---|---|---|
| `aw` | `&[ComplexQ23]` | A full spectrum array. |
| `model` | `&ModelFixed` | Supplies `wo` and `l`. |

**Returns:** `[ComplexQ23; MAX_AMP + 1]`. **Errors:** none. **Special concerns:** `pub(crate)`, compiled only in tests. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/envelope.rs`. **Signature:** `pub(crate) fn sample_filter_phase_fixed(aw: &[ComplexQ23], model: &ModelFixed) -> [ComplexQ23; MAX_AMP + 1]`. **See also:** `sample_filter_phase`; test `apply_first_harmonic_correction_fixed_matches_the_float_version_on_both_sides_of_the_threshold` (`codec2_3200/envelope.rs`).

## Fixed-point FFT, logarithm and trigonometry

### `ComplexQ23::mul` [@ANCHOR: ComplexQ23::mul]

Multiplies two Q23 complex numbers and rescales the product to Q23 with round-half-up. When every component is below 2^30 in magnitude it takes a plain `i64` path; otherwise an exact `i128` path. The two paths give bit-identical results, so the choice only affects speed. The FFT butterflies call it for every twiddle product.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `ComplexQ23` | Left operand, `re` and `im` in Q23. |
| `other` | `ComplexQ23` | Right operand. |

**Returns:** `ComplexQ23`, the product in Q23. **Errors:** none; the `i64` path cannot overflow below the 2^30 bound, and the `i128` path narrows through `rshift_round_i128`, which debug-asserts that the result fits. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_fft.rs`. **Signature:** `pub(crate) fn mul(self, other: ComplexQ23) -> ComplexQ23`. **See also:** `rshift_round_i128`; test `decoder_matches_the_real_reference_decoder_on_a_real_captured_synthetic_signal_bitstream` (`codec2_3200/mod.rs`).

### `fixed_fft:rshift_round_i128` [@ANCHOR: fixed_fft:rshift_round_i128]

Round-half-up right shift of an `i128` accumulator that narrows to `i64`: adds `2^(n-1)` then shifts by `n`. A debug assertion checks that the result fits in `i64` (the FFT butterflies stay far below that).

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i128` | The wide accumulator. |
| `n` | `u32` | Shift amount, 1 or more (0 would underflow the rounding term). |

**Returns:** `i64`, the rounded shifted value. **Errors:** panics in debug builds if the result does not fit `i64`; in release it truncates. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_fft.rs`. **Signature:** `pub(crate) fn rshift_round_i128(x: i128, n: u32) -> i64`. **See also:** `ComplexQ23::mul`; tests `sparse_harmonic_inverse_is_bit_identical_to_the_dense_reference_at_the_used_outputs` (`codec2_3200/fixed_fft.rs`), `rshift_round_i128_rounds_half_up_and_narrows_wide_accumulators` (`codec2_3200/fixed_fft.rs`).

### `build_bit_reverse_table` [@ANCHOR: build_bit_reverse_table]

Computes, at compile time, the bit-reversal permutation for an `N`-point transform as `u16` entries: entry `i` is `i` with its `log2(N)` low bits reversed. The in-place FFT uses it to reorder its input.

| Argument | Type | Meaning |
|---|---|---|
| `N` | const generic `usize` | Transform size; a power of two of at most 65536. |

**Returns:** `[u16; N]`. **Errors:** none (a non-power-of-two `N` gives a meaningless table; the sizes used are fixed). **Special concerns:** a `const fn`, evaluated by the compiler, so no runtime cost and no state. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_fft.rs`. **Signature:** `const fn build_bit_reverse_table<const N: usize>() -> [u16; N]`. **See also:** `fft_bit_reverse_table`; test `twiddle_tables_match_their_own_generating_formula` (`codec2_3200/fixed_fft.rs`).

### `fft_twiddles_q23` [@ANCHOR: fft_twiddles_q23]

Test helper (`#[cfg(test)]`) that returns the twiddle-factor table of the `N`-point fixed-point transform as `(re, im)` pairs in Q23, so tests can check the table against an independent computation.

| Argument | Type | Meaning |
|---|---|---|
| `N` | const generic `usize` | Transform size with a table implementation (`Size<N>: FftTables`). |

**Returns:** `&'static [(i32, i32)]`. **Errors:** none. **Special concerns:** compiled only in tests; reads a static table. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_fft.rs`. **Signature:** `fn fft_twiddles_q23<const N: usize>() -> &'static [(i32, i32)] where Size<N>: FftTables`. **See also:** `fft_bit_reverse_table`; test `twiddle_tables_match_their_own_generating_formula` (`codec2_3200/fixed_fft.rs`).

### `fft_bit_reverse_table` [@ANCHOR: fft_bit_reverse_table]

Test helper (`#[cfg(test)]`) that returns the bit-reversal table of the `N`-point fixed-point transform, so tests can check it against `build_bit_reverse_table`.

| Argument | Type | Meaning |
|---|---|---|
| `N` | const generic `usize` | Transform size with a table implementation. |

**Returns:** `&'static [u16]`. **Errors:** none. **Special concerns:** compiled only in tests; reads a static table. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_fft.rs`. **Signature:** `fn fft_bit_reverse_table<const N: usize>() -> &'static [u16] where Size<N>: FftTables`. **See also:** `build_bit_reverse_table`; test `twiddle_tables_match_their_own_generating_formula` (`codec2_3200/fixed_fft.rs`).

### `log2_lut_generic_fixed` [@ANCHOR: log2_lut_generic_fixed]

Computes `log2(x)` for a positive `f32` without float arithmetic until the final sum: the exponent comes from the IEEE-754 bits, and the mantissa's logarithm is interpolated linearly in a Q23 table, using the raw mantissa bits as the interpolation weight. The table has `2^bits + 1` entries.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `f32` | The value; must be positive and normal. |
| `bits` | `u32` | Table resolution: the table has `2^bits` intervals. |
| `table_q23` | `&[i32]` | The mantissa-logarithm table in Q23, length `2^bits + 1`. |

**Returns:** `f32`, `log2(x)`. **Errors:** panics in debug builds if `x` is not positive; the result for zero, negative or subnormal input is unspecified in release. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_point.rs`. **Signature:** `fn log2_lut_generic_fixed(x: f32, bits: u32, table_q23: &[i32]) -> f32`. **See also:** `exp2_lut_generic_fixed`, `log2_q23`; test `a_deliberately_coarse_4_bit_lut_produces_real_index_mismatches_confirming_the_test_above_is_not_vacuous` (`codec2_3200/fixed_point.rs`).

### `f32_to_q_exact_round` [@ANCHOR: f32_to_q_exact_round]

Converts an `f32` to a Q format with `frac_bits` fractional bits with exact rounding: the 24-bit significand is shifted, and the magnitude is rounded half up (halves go away from zero). Zero maps to zero.

| Argument | Type | Meaning |
|---|---|---|
| `y` | `f32` | The value; must be zero or a normal number. |
| `frac_bits` | `u32` | Number of fractional bits of the result, such that the shifted significand fits 40 bits. |

**Returns:** `i64`, `y * 2^frac_bits` rounded. **Errors:** panics in debug builds for a subnormal `y` or one too large for the format; a shift of 64 or more gives 0. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_point.rs`. **Signature:** `pub(crate) fn f32_to_q_exact_round(y: f32, frac_bits: u32) -> i64`. **See also:** `exp2_lut_generic_fixed`; test `postfilter_lut_decisions_match_plain_float_across_a_real_temporal_replay` (`codec2_3200/fixed_point.rs`).

### `exp2_lut_generic_fixed` [@ANCHOR: exp2_lut_generic_fixed]

The mirror image of `log2_lut_generic_fixed`: computes `2^y` for an `f32` by converting `y` exactly to Q24 (`f32_to_q_exact_round`), splitting it into a floor and a fraction, interpolating the fraction in a Q23 table and rebuilding the result as an IEEE-754 bit pattern with the floor as the exponent.

| Argument | Type | Meaning |
|---|---|---|
| `y` | `f32` | The exponent; `floor(y) + 127` must be a valid biased exponent (1..=254). |
| `bits` | `u32` | Table resolution. |
| `table_frac_q23` | `&[i32]` | Table of `2^f - 1` in Q23 for `f` in `[0, 1]`, length `2^bits + 1`. |

**Returns:** `f32`, `2^y`. **Errors:** panics in debug builds if the result would be outside the representable exponent range or the interpolation leaves the mantissa range. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_point.rs`. **Signature:** `fn exp2_lut_generic_fixed(y: f32, bits: u32, table_frac_q23: &[i32]) -> f32`. **See also:** `log2_lut_generic_fixed`; test `log2_lut_generic_fixed_handles_its_own_index_boundaries_correctly` (`codec2_3200/fixed_point.rs`).

### `log2_q23` [@ANCHOR: log2_q23]

The integer-in, integer-out base-2 logarithm of a positive Q23 value, returning Q23: it normalises by counting leading zeros and table-interpolates the mantissa. Zero (or negative) input is treated as the smallest positive value, 1, so the result is finite. On 64-bit targets it takes a native 64-bit path and on others a split 32-bit path; both give the same result.

| Argument | Type | Meaning |
|---|---|---|
| `x_q23` | `i64` | The value in Q23; at most 2^62. |

**Returns:** `i64`, `log2(x)` in Q23 (negative for values below 1.0). **Errors:** none. **Special concerns:** `pub(crate)` and pure; the table is a shared static. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_point.rs`. **Signature:** `pub(crate) fn log2_q23(x_q23: i64) -> i64`. **See also:** `exp2_q23`; tests `exp2_q23_reference` (`codec2_3200/fixed_point.rs`), `postfilter_lut_decisions_match_plain_float_across_a_real_temporal_replay` (`codec2_3200/fixed_point.rs`), `log2_q23_matches_log2_lut_across_a_wide_dynamic_range` (`codec2_3200/fixed_point.rs`).

### `exp2_q23` [@ANCHOR: exp2_q23]

Computes `2^y` for a Q23 exponent, returning Q23: the integer part of `y` is applied as a shift, the fractional part is table-interpolated. A very negative `y` (floor below -24) underflows to 0; a very large `y` (floor of 39 or more) overflows `i64` and is debug-asserted.

| Argument | Type | Meaning |
|---|---|---|
| `y_q23` | `i64` | The exponent in Q23. |

**Returns:** `i64`, `2^y` in Q23. **Errors:** panics in debug builds when `floor(y) >= 39`; in release the shift is meaningless. **Special concerns:** `pub(crate)` and pure; the table is a shared static. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/fixed_point.rs`. **Signature:** `pub(crate) fn exp2_q23(y_q23: i64) -> i64`. **See also:** `log2_q23`; tests `exp2_q23_reference` (`codec2_3200/fixed_point.rs`), `log2_q23_handles_x_less_than_one_correctly` (`codec2_3200/fixed_point.rs`).

### `sin_cos_q23` [@ANCHOR: sin_cos_q23]

Returns `(cos, sin)` as a Q23 complex number (`re` is the cosine, `im` the sine) for a binary angle in a `u32` (the full range is one turn). It indexes a 4096-cell (4097-point) table with the top 12 bits and interpolates linearly with the rest.

| Argument | Type | Meaning |
|---|---|---|
| `angle_q32` | `u32` | Angle as a fraction of a turn times 2^32 (0 is 0 degrees, 2^31 is 180 degrees). |

**Returns:** `ComplexQ23`, `cos + j sin`. **Errors:** none. **Special concerns:** `pub(crate)` and pure; tables are static. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/trig_fixed.rs`. **Signature:** `pub(crate) fn sin_cos_q23(angle_q32: u32) -> ComplexQ23`. **See also:** `ComplexQ23::mul`; test `sin_cos_q23` (`codec2_3200/trig_fixed.rs`).

## Floating-point LPC analysis (reference, and the live 1600 encoder)

### `autocorrelate` [@ANCHOR: autocorrelate]

Computes the autocorrelation `R[j] = sum_i wn[i] * wn[i + j]` for lags 0 to 10 over the windowed speech buffer. It is the first step of LPC analysis: `levinson_durbin` turns it into predictor coefficients.

| Argument | Type | Meaning |
|---|---|---|
| `wn` | `&[f32]` | The windowed analysis buffer; must be longer than 10 samples. |

**Returns:** `Autocorr`, 11 values `R[0..=10]`. **Errors:** panics (subtraction underflow) if `wn` has 10 or fewer samples. **Special concerns:** `pub(crate)` and pure; cost 11 passes over the buffer. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/lpc.rs`. **Signature:** `pub(crate) fn autocorrelate(wn: &[f32]) -> Autocorr`. **See also:** `levinson_durbin`, `lpc_energy`; test `build_p_q_matches_the_real_reference_p_q_on_real_captured_data` (`codec2_3200/floating_reference/lpc.rs`).

### `levinson_durbin` [@ANCHOR: levinson_durbin]

Solves for the ten predictor coefficients from the autocorrelation by the Levinson-Durbin recursion (`ak[0] = 1`). A reflection coefficient larger than 1 in magnitude is replaced by 0, and the recursion stops, leaving the remaining coefficients zero, when the residual energy reaches zero or below (silence), instead of dividing 0 by 0.

| Argument | Type | Meaning |
|---|---|---|
| `r` | `&Autocorr` | The autocorrelation from `autocorrelate`. |

**Returns:** `LpcCoeffs`, `a[0..=10]`. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/lpc.rs`. **Signature:** `pub(crate) fn levinson_durbin(r: &Autocorr) -> LpcCoeffs`. **See also:** `autocorrelate`, `lpc_to_lsp`; tests `lpc_energy` (`codec2_3200/floating_reference/lpc.rs`), `levinson_durbin_does_not_produce_nan_when_a_reflection_coefficient_hits_the_clamp_boundary_exactly` (`codec2_3200/floating_reference/lpc.rs`).

### `build_p_q` [@ANCHOR: build_p_q]

Forms the two polynomials `P` and `Q` (the LPC filter plus and minus its mirror image) in Chebyshev form, as six coefficients each; the interleaved roots of the two are the line spectral pair (LSP) frequencies. The coefficients are built by the usual recurrence and the first five of each are doubled.

| Argument | Type | Meaning |
|---|---|---|
| `ak` | `&LpcCoeffs` | The LPC coefficients. |

**Returns:** `([f32; 6], [f32; 6])`: `P` and `Q`. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/lpc.rs`. **Signature:** `pub(crate) fn build_p_q(ak: &LpcCoeffs) -> ([f32; 6], [f32; 6])`. **See also:** `lpc_to_lsp`, `find_next_root`; test `lpc_to_lsp_matches_the_real_reference_on_real_captured_ak_data` (`codec2_3200/floating_reference/lpc.rs`).

### `find_next_root` [@ANCHOR: find_next_root]

Finds one root of such a polynomial: the coefficients are converted to Q23 and the shared root finder sweeps `x` downward from a start point in 0.01 steps until the sign changes, then bisects six times. It returns `None` when the sweep reaches -1 without a sign change.

| Argument | Type | Meaning |
|---|---|---|
| `poly` | `&[f32; 6]` | `P` or `Q` from `build_p_q`. |
| `x_start` | `f32` | Where to start the downward sweep, at most 1.0. |

**Returns:** `Option<f32>`, the root `x = cos(omega)`. **Errors:** `None` when no sign change is found before -1. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/lpc.rs`. **Signature:** `pub(crate) fn find_next_root(poly: &[f32; 6], x_start: f32) -> Option<f32>`. **See also:** `lpc_to_lsp`, `build_p_q`; test `autocorrelate_matches_the_real_reference_r_on_a_synthetic_signals_real_captured_wn_data` (`codec2_3200/floating_reference/lpc.rs`).

### `lpc_to_lsp` [@ANCHOR: lpc_to_lsp]

Converts LPC coefficients to the ten LSP frequencies: it finds the ten roots in turn, alternating between `P` and `Q`, each search starting where the last root was found, and returns their arccosines in radians in increasing order.

| Argument | Type | Meaning |
|---|---|---|
| `ak` | `&LpcCoeffs` | The LPC coefficients. |

**Returns:** `Option<[f32; 10]>`, the LSP frequencies in radians (0 to pi). **Errors:** `None` if fewer than ten roots are found (an unstable or degenerate filter). **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/lpc.rs`. **Signature:** `pub(crate) fn lpc_to_lsp(ak: &LpcCoeffs) -> Option<[f32; LPC_ORD]>`. **See also:** `build_p_q`, `find_next_root`; test `levinson_durbin_reflection_coefficients_stay_within_the_construction_bound` (`codec2_3200/floating_reference/lpc.rs`).

### `lpc_energy` [@ANCHOR: lpc_energy]

Computes the prediction-error energy `sum_i ak[i] * R[i]`. It has to be taken before bandwidth expansion or it can come out negative.

| Argument | Type | Meaning |
|---|---|---|
| `ak` | `&LpcCoeffs` | The LPC coefficients, before bandwidth expansion. |
| `r` | `&Autocorr` | The autocorrelation they came from. |

**Returns:** `f32`, the residual energy. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/lpc.rs`. **Signature:** `pub(crate) fn lpc_energy(ak: &LpcCoeffs, r: &Autocorr) -> f32`. **See also:** `levinson_durbin`, `analyse_lsps_and_energy`; test `find_next_root_locates_known_chebyshev_roots_and_only_searches_downward` (`codec2_3200/floating_reference/lpc.rs`).

## Pitch estimation

### `NlpState::default` [@ANCHOR: NlpState::default]

Sets up the float pitch estimator's state: an empty buffer of squared speech (`sq`, 320 samples), zero DC-notch memory, a previous pitch of 100 Hz, and a planned 512-point forward FFT with its work buffer.

| Argument | Type | Meaning |
|---|---|---|
| (none) | | |

**Returns:** an `NlpState { sq, mem_x, mem_y, prev_f0, fft, fft_buf }`. **Errors:** none. **Special concerns:** allocates the FFT plan through `rustfft`'s planner (a heap allocation, done once per estimator). Not shared between threads while in use (it is mutated by `nlp`). No transmit side effects.

**Location:** `src/codec2_3200/floating_reference/nlp.rs`. **Signature:** `fn default() -> Self`. **See also:** `nlp`; test `estimate_synthetic_pitch_at_amp` (`codec2_3200/floating_reference/nlp.rs`).

### `decimate` [@ANCHOR: decimate]

Low-pass filters the squared signal with the 25-tap filter from `lowpass_coeffs` and keeps every fifth sample (`NLP_DEC` = 5), giving 64 values for the 320-sample buffer. The buffer edge is replicated at the borders (indexes are clamped).

| Argument | Type | Meaning |
|---|---|---|
| `sq` | `&[f32; 320]` | The squared, notched speech buffer. |

**Returns:** `[f32; 64]`. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/nlp.rs`. **Signature:** `pub(crate) fn decimate(sq: &[f32; M_PITCH]) -> [f32; NDEC]`. **See also:** `lowpass_coeffs`, `nlp`; test `dc_notch_fixed_matches_the_float_dc_notch_on_realistic_amplitude_input` (`codec2_3200/nlp.rs`).

### `correct_sub_multiples` [@ANCHOR: correct_sub_multiples]

Corrects octave errors of the pitch estimate. It walks down through integer sub-multiples of the strongest spectral bin (`gmax_bin / 2`, `/ 3`, and so on while at least `min_bin`) and, in a search window of 0.8 to 1.2 times each sub-multiple, looks for the largest peak. It moves the estimate to that peak when the peak is a local maximum and above `CNLP` (0.3) of the global peak, or half that when the window contains the previous frame's pitch bin. The last accepted sub-multiple wins.

| Argument | Type | Meaning |
|---|---|---|
| `power` | `&[f32]` | Power spectrum bins 0 to 256. |
| `gmax` | `f32` | Power of the strongest bin. |
| `gmax_bin` | `usize` | Index of the strongest bin. |
| `prev_f0_bin` | `usize` | Previous frame's pitch as a bin index. |
| `min_bin` | `usize` | Lowest allowed bin (the 400 Hz limit). |

**Returns:** `usize`, the corrected bin index (`gmax_bin` when no sub-multiple qualifies). **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/nlp.rs`. **Signature:** `pub(crate) fn correct_sub_multiples(power: &[f32], gmax: f32, gmax_bin: usize, prev_f0_bin: usize, min_bin: usize) -> usize`. **See also:** `nlp`, `correct_sub_multiples_fixed`; test `finds_the_fundamental_of_a_synthetic_voiced_like_signal_across_the_valid_pitch_range` (`codec2_3200/floating_reference/nlp.rs`).

### `dc_notch` [@ANCHOR: dc_notch]

The first-order DC blocker `y = x - x_prev + 0.95 * y_prev`, applied to the squared speech so the spectrum's DC term does not swamp the pitch peak. One sample in, one out; the two memory values are updated in place.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `f32` | Input sample. |
| `mem_x` | `&mut f32` | Previous input; updated. |
| `mem_y` | `&mut f32` | Previous output; updated. |

**Returns:** `f32`, the filtered sample. **Errors:** none. **Special concerns:** `pub(crate)`; mutates only the two memory references. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/nlp.rs`. **Signature:** `pub(crate) fn dc_notch(x: f32, mem_x: &mut f32, mem_y: &mut f32) -> f32`. **See also:** `nlp`; test `correct_sub_multiples_leaves_the_global_peak_alone_when_no_sub_multiple_qualifies` (`codec2_3200/floating_reference/nlp.rs`).

### `nlp` [@ANCHOR: nlp]

The whole float pitch estimator for the newest 80 samples: square them, notch out DC, add 1, store in the history, decimate by 5, apply a Hann window, run the 512-point FFT, take the power, find the strongest bin between the 400 Hz and 50 Hz limits, correct sub-multiples, and convert the bin to hertz (bin times 3.125 Hz). It remembers the result as the previous pitch for the next frame.

| Argument | Type | Meaning |
|---|---|---|
| `state` | `&mut NlpState` | Estimator state: history, notch memory, previous pitch, FFT; updated. |
| `sn` | `&[f32; 320]` | The speech buffer; its last 80 samples are the new ones. |

**Returns:** `f32`, the pitch in Hz. **Errors:** none. **Special concerns:** `pub(crate)`; mutates `state`, so the frames must be processed in order by one owner. Runs one 512-point FFT per call. No I/O. No transmit side effects.

**Location:** `src/codec2_3200/floating_reference/nlp.rs`. **Signature:** `pub(crate) fn nlp(state: &mut NlpState, sn: &[f32; M_PITCH]) -> f32`. **See also:** `decimate`, `dc_notch`, `correct_sub_multiples`; test `estimate_synthetic_pitch_at_amp` (`codec2_3200/floating_reference/nlp.rs`).

### `lowpass_coeffs` [@ANCHOR: lowpass_coeffs]

Returns the cached 25-tap Hann-windowed sinc low-pass filter (cut-off 0.1 cycles per sample, `0.5 / NLP_DEC`) used before decimation. It is designed on first use and kept in a `OnceLock`.

| Argument | Type | Meaning |
|---|---|---|
| (none) | | |

**Returns:** `&'static [f32; 25]`. **Errors:** none. **Special concerns:** `pub(crate)`; thread-safe lazy initialisation, read-only afterwards. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/nlp.rs`. **Signature:** `pub(crate) fn lowpass_coeffs() -> &'static [f32; LPF_TAPS]`. **See also:** `decimate`, `decimate_fixed`; test `dc_notch_fixed_matches_the_float_dc_notch_on_realistic_amplitude_input` (`codec2_3200/nlp.rs`).

### `decimate_fixed` [@ANCHOR: decimate_fixed]

The integer decimation of the squared signal by 5 with the 25-tap Q23 low-pass. It has two interior fast paths that fold the symmetric taps (when all values fit in 30 bits, or in 31 bits with a plain 32-bit multiply) and a general clamped form for the borders or large values; all three give bit-identical results. The sum is rounded and shifted back to the input scale.

| Argument | Type | Meaning |
|---|---|---|
| `sq` | `&[i64; 320]` | The squared, notched speech buffer in integer form. |

**Returns:** `[i64; 64]`. **Errors:** none. **Special concerns:** private and pure; the fast paths are chosen from the largest magnitude in the buffer. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/nlp.rs`. **Signature:** `fn decimate_fixed(sq: &[i64; M_PITCH]) -> [i64; NDEC]`. **See also:** `decimate`, `lowpass_coeffs`; test `dc_notch_fixed_matches_the_float_dc_notch_on_realistic_amplitude_input` (`codec2_3200/nlp.rs`).

### `nlp:fft_fixed` [@ANCHOR: nlp:fft_fixed]

Runs the estimator's 512-point transform on its 64 non-zero decimated inputs through the shared size-specialised kernel (`fixed_fft::pitch_fft_512`), which skips the stages that only see zeros; a compile-time assertion keeps `PE_FFT_SIZE == 8 * NDEC`. Only the magnitude of the result is used afterwards.

| Argument | Type | Meaning |
|---|---|---|
| `input` | `&[i64; 64]` | Windowed decimated samples. |
| `re` | `&mut [i64; 512]` | Real output (and work) buffer. |
| `im` | `&mut [i64; 512]` | Imaginary output (and work) buffer. |

**Returns:** nothing; the result is in `re` and `im`. **Errors:** none. **Special concerns:** private; overwrites both buffers, no heap, no locks. No transmit side effects.

**Location:** `src/codec2_3200/nlp.rs`. **Signature:** `fn fft_fixed(input: &[i64; NDEC], re: &mut [i64; PE_FFT_SIZE], im: &mut [i64; PE_FFT_SIZE])`. **See also:** `nlp_fixed`, `fixed_fft::pitch_fft_512`; tests `fft_fixed_full` (`codec2_3200/nlp.rs`), `pruned_pitch_transform_bins_match_the_dense_transform` (`codec2_3200/nlp.rs`).

### `correct_sub_multiples_fixed` [@ANCHOR: correct_sub_multiples_fixed]

The integer version of the sub-multiple correction, on the 128-bit power spectrum (through the `PowerSource` trait so the caller can compute power on demand): the 0.8 and 1.2 window factors are the exact ratios 8/10 and 12/10, and the threshold `CNLP * gmax` (halved when the window contains the previous pitch bin) is kept in 128 bits with rounding.

| Argument | Type | Meaning |
|---|---|---|
| `power` | `&P` where `P: PowerSource + ?Sized` | Source of the power of each bin (`at`) and the number of bins (`len`). |
| `gmax` | `i128` | Power of the strongest bin. |
| `gmax_bin` | `usize` | Index of the strongest bin. |
| `prev_f0_bin` | `usize` | Previous pitch as a bin index. |
| `min_bin` | `usize` | Lowest allowed bin. |

**Returns:** `usize`, the corrected bin index. **Errors:** none. **Special concerns:** private and pure apart from calling `power.at`. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/nlp.rs`. **Signature:** `fn correct_sub_multiples_fixed<P: PowerSource + ?Sized>(power: &P, gmax: i128, gmax_bin: usize, prev_f0_bin: usize, min_bin: usize) -> usize`. **See also:** `correct_sub_multiples`; tests `nlp_fixed_agrees_with_the_float_reference_across_a_wide_synthetic_sweep` (`codec2_3200/nlp.rs`), `decimate_fixed_matches_the_float_decimate_on_realistic_amplitude_input` (`codec2_3200/nlp.rs`).

### `nlp_fixed` [@ANCHOR: nlp_fixed]

Returns the integer pitch estimator's result in hertz as an `f32` (bin index times 3.125 Hz), for tests and for the other codec modes that want hertz. The estimate itself comes from `nlp_fixed_bin`, which uses only integer arithmetic.

| Argument | Type | Meaning |
|---|---|---|
| `state` | `&mut NlpStateFixed` | Fixed-point estimator state; updated. |
| `sn` | `&[i16; 320]` | The 16-bit speech buffer; its last 80 samples are the new ones. |

**Returns:** `f32`, the pitch in Hz. **Errors:** none. **Special concerns:** public; mutates `state`, frames in order by one owner. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/nlp.rs`. **Signature:** `pub fn nlp_fixed(state: &mut NlpStateFixed, sn: &[i16; M_PITCH]) -> f32`. **See also:** `nlp`, `fft_fixed`; test `estimate_synthetic_pitch_fixed_at_amp` (`codec2_3200/nlp.rs`).

## Voicing decision

### `is_voiced` [@ANCHOR: is_voiced]

Judges a 10 ms block voiced when its energy is more than 12 dB above a tracked noise floor and its zero-crossing rate is below 0.15. The noise floor (starting at -20 dB) is updated, with weight 0.05, only during unvoiced blocks, so speech does not raise it.

| Argument | Type | Meaning |
|---|---|---|
| `state` | `&mut VoicingState` | Holds the noise floor in dB; updated for unvoiced blocks. |
| `samples` | `&[f32]` | The 80-sample block. |

**Returns:** `bool`, true when voiced. **Errors:** none; an empty block is not meaningful (callers pass the 80-sample block). **Special concerns:** `pub(crate)`; mutates `state`, blocks in order. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/voicing.rs`. **Signature:** `pub(crate) fn is_voiced(state: &mut VoicingState, samples: &[f32]) -> bool`. **See also:** `is_voiced_fixed`; test `white_noise` (`codec2_3200/floating_reference/voicing.rs`).

### `is_voiced_fixed` [@ANCHOR: is_voiced_fixed]

The integer voicing decision without logarithms: the 12 dB margin becomes a linear energy ratio (about 15.85) held in Q16, the zero-crossing test is the cross-multiplication `crossings * 20 < 3 * (n - 1)` (rate below 0.15), and an empty block is judged unvoiced. The noise floor energy is updated by a rounded 1/20 step during unvoiced blocks.

| Argument | Type | Meaning |
|---|---|---|
| `state` | `&mut VoicingStateFixed` | Holds the noise floor energy; updated for unvoiced blocks. |
| `samples` | `&[i16]` | The block of 16-bit samples. |

**Returns:** `bool`, true when voiced. **Errors:** none; an empty block returns false. **Special concerns:** public; mutates `state`, blocks in order. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/voicing.rs`. **Signature:** `pub fn is_voiced_fixed(state: &mut VoicingStateFixed, samples: &[i16]) -> bool`. **See also:** `is_voiced`; test `is_voiced_fixed_does_not_panic_on_an_empty_slice` (`codec2_3200/voicing.rs`).

## Codec2 3200 quantisers

### `encode_wo` [@ANCHOR: encode_wo]

Quantises a pitch (`Wo` in radians per sample) to a 7-bit index over `2*pi/160` to `2*pi/20` using the shared uniform quantiser. The value is clamped to the range.

| Argument | Type | Meaning |
|---|---|---|
| `wo` | `f32` | Pitch in radians per sample. |

**Returns:** `u32`, the index 0..=127. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn encode_wo(wo: f32) -> u32`. **See also:** `decode_wo`, `quantize_linear`; tests `read_dump` (`codec2_3200/quantise.rs`), `decode_energy_fixed_matches_decode_energy_on_every_valid_index` (`codec2_3200/quantise.rs`).

### `decode_wo` [@ANCHOR: decode_wo]

Maps a 7-bit pitch index back to radians per sample as `min + step * index`, `step = (max - min) / 128`.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | The index 0..=127. |

**Returns:** `f32`, the pitch. **Errors:** none; an index above 127 extrapolates past the range. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn decode_wo(index: u32) -> f32`. **See also:** `encode_wo`, `dequantize_linear`; test `read_dump` (`codec2_3200/quantise.rs`).

### `decode_wo_fixed` [@ANCHOR: decode_wo_fixed]

The Q23 version of `decode_wo`: `w0_min + w0_step * index` with the minimum and step held as Q23 constants, so no rescale is needed.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | The index 0..=127. |

**Returns:** `i64`, the pitch in Q23 radians per sample. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn decode_wo_fixed(index: u32) -> i64`. **See also:** `decode_wo`; test `decode_lsps_delta_scalar_fixed_matches_the_float_version_within_quantization_noise_on_real_captured_indices` (`codec2_3200/quantise.rs`).

### `encode_energy` [@ANCHOR: encode_energy]

Turns a linear frame energy (floored at 1e-12) into decibels with the table-driven base-2 logarithm and quantises it to a 5-bit index over -10 to 40 dB.

| Argument | Type | Meaning |
|---|---|---|
| `e_linear` | `f32` | Frame energy, linear scale. |

**Returns:** `u32`, the index 0..=31. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn encode_energy(e_linear: f32) -> u32`. **See also:** `decode_energy`, `quantize_linear`; tests `wo_quantizer_round_trips_within_one_step` (`codec2_3200/quantise.rs`), `decode_energy_fixed_matches_decode_energy_on_every_valid_index` (`codec2_3200/quantise.rs`).

### `decode_energy` [@ANCHOR: decode_energy]

The inverse of `encode_energy`: dequantises the index to decibels and converts back to a linear energy with the exp2 table.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | The index 0..=31. |

**Returns:** `f32`, the linear frame energy. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn decode_energy(index: u32) -> f32`. **See also:** `encode_energy`; test `wo_quantizer_round_trips_within_one_step` (`codec2_3200/quantise.rs`).

### `decode_energy_fixed` [@ANCHOR: decode_energy_fixed]

The Q23 version of `decode_energy`: computes the base-2 exponent `y` from the index in Q23 (`y_min + y_step * index`) and returns `exp2_q23(y)`, the linear energy in Q23.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | The index 0..=31. |

**Returns:** `i64`, the energy in Q23. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn decode_energy_fixed(index: u32) -> i64`. **See also:** `decode_energy`, `exp2_q23`; test `decode_wo_fixed_matches_decode_wo_on_every_valid_index` (`codec2_3200/quantise.rs`).

### `quantize_linear` [@ANCHOR: quantize_linear]

The shared uniform quantiser: `levels * (v - min) / (max - min) + 0.5`, truncated toward zero and clamped to `0..levels`, with `levels = 2^bits`. Values outside the range saturate at the first or last index.

| Argument | Type | Meaning |
|---|---|---|
| `value` | `f32` | The value to quantise. |
| `min` | `f32` | Lowest value of the range. |
| `max` | `f32` | Highest value of the range; must differ from `min`. |
| `bits` | `u32` | Index width, at most 31. |

**Returns:** `u32` index in `0..2^bits`. **Errors:** none (a NaN input gives index 0). **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub(crate) fn quantize_linear(value: f32, min: f32, max: f32, bits: u32) -> u32`. **See also:** `dequantize_linear`; tests `read_dump` (`codec2_3200/quantise.rs`), `decode_energy_fixed_matches_decode_energy_on_every_valid_index` (`codec2_3200/quantise.rs`).

### `dequantize_linear` [@ANCHOR: dequantize_linear]

Returns `min + step * index` with `step = (max - min) / levels`: the lower edge of the index's interval, not its centre. The inverse of `quantize_linear` up to the quantisation step.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | The index. |
| `min` | `f32` | Lowest value of the range. |
| `max` | `f32` | Highest value of the range. |
| `bits` | `u32` | Index width. |

**Returns:** `f32`. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub(crate) fn dequantize_linear(index: u32, min: f32, max: f32, bits: u32) -> f32`. **See also:** `quantize_linear`; test `read_dump` (`codec2_3200/quantise.rs`).

### `encode_lsps_delta_scalar` [@ANCHOR: encode_lsps_delta_scalar]

Quantises the ten LSPs of a frame to ten 5-bit indexes (float reference): the first as an absolute frequency in hertz, each later one as the delta from the previous reconstructed (quantised) value, so quantisation errors do not accumulate. Each dimension has its own 32-level table.

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&[f32; 10]` | The LSP frequencies in radians, increasing, 0 to pi. |

**Returns:** `[u32; 10]`, indexes 0..=31. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/quantise.rs`. **Signature:** `pub(crate) fn encode_lsps_delta_scalar(lsp: &[f32; LPC_ORD]) -> [u32; LPC_ORD]`. **See also:** `lsp_dim_nearest_level`, `decode_lsps_delta_scalar`; test `lsp_dim_nearest_level` (`codec2_3200/floating_reference/quantise.rs`).

### `lsp_dim_nearest_level` [@ANCHOR: lsp_dim_nearest_level]

Picks the closest of the 32 levels of one LSP dimension to a target delta in hertz, searching all levels; on an exact tie the lowest index wins.

| Argument | Type | Meaning |
|---|---|---|
| `dim` | `&LspDim` | The dimension's step description. |
| `target_hz` | `f32` | The delta to represent, in hertz. |

**Returns:** `u32`, the level 0..=31. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/floating_reference/quantise.rs`. **Signature:** `pub(crate) fn lsp_dim_nearest_level(dim: &LspDim, target_hz: f32) -> u32`. **See also:** `encode_lsps_delta_scalar`; test `reference_encode` (`codec2_3200/floating_reference/quantise.rs`).

### `decode_lsps_delta_scalar` [@ANCHOR: decode_lsps_delta_scalar]

Rebuilds the ten LSPs from their indexes: it accumulates the dequantised deltas in hertz and converts each running sum to radians (times `pi / 4000`).

| Argument | Type | Meaning |
|---|---|---|
| `indexes` | `&[u32; 10]` | The ten indexes, 0..=31 each. |

**Returns:** `[f32; 10]`, LSP frequencies in radians. **Errors:** none; an index above 31 extrapolates the table formula. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn decode_lsps_delta_scalar(indexes: &[u32; LPC_ORD]) -> [f32; LPC_ORD]`. **See also:** `encode_lsps_delta_scalar`; test `lsp_dim_nearest_level_q16_matches_the_float_version_across_a_dense_sweep` (`codec2_3200/quantise.rs`).

### `lsp_dim_value_hz_q16` [@ANCHOR: lsp_dim_value_hz_q16]

Gives the frequency in Q16 hertz of one level of one LSP dimension: uniform steps of `step1` up to the dimension's breakpoint, then a second step size `step2` after it. Level `n` is `(n + 1)` steps, so level 0 is not zero.

| Argument | Type | Meaning |
|---|---|---|
| `dim` | `&LspDimQ16` | `step1_q16`, `step2_q16` and `breakpoint`. |
| `level` | `u32` | The level 0..=31. |

**Returns:** `i64`, hertz in Q16. **Errors:** none. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `fn lsp_dim_value_hz_q16(dim: &LspDimQ16, level: u32) -> i64`. **See also:** `lsp_dim_nearest_level_q16`; test `encode_lsps_delta_scalar_fixed_matches_the_float_version_exactly_on_real_captured_lsp_data` (`codec2_3200/quantise.rs`).

### `lsp_dim_nearest_level_q16` [@ANCHOR: lsp_dim_nearest_level_q16]

Searches the 32 levels of one dimension by Q16 distance to the target and returns the nearest, keeping the first level on a tie. The integer twin of `lsp_dim_nearest_level`.

| Argument | Type | Meaning |
|---|---|---|
| `dim` | `&LspDimQ16` | The dimension's steps. |
| `target_q16` | `i64` | The target delta in Q16 hertz. |

**Returns:** `u32`, the level 0..=31. **Errors:** none. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `fn lsp_dim_nearest_level_q16(dim: &LspDimQ16, target_q16: i64) -> u32`. **See also:** `lsp_dim_value_hz_q16`; tests `lsp_dim_nearest_level_q16_keeps_the_lower_index_on_an_exact_tie` (`codec2_3200/quantise.rs`), `decode_energy_fixed_matches_decode_energy_on_every_valid_index` (`codec2_3200/quantise.rs`).

### `encode_lsps_delta_scalar_fixed` [@ANCHOR: encode_lsps_delta_scalar_fixed]

Quantises the ten LSPs with integer arithmetic: it converts the float radians to Q23 (rounding) and delegates to the integer encoder `encode_lsps_delta_scalar_q23`. The result matches the float encoder except where rounding changes a nearest-level decision.

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&[f32; 10]` | The LSP frequencies in radians. |

**Returns:** `[u32; 10]`, indexes 0..=31. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn encode_lsps_delta_scalar_fixed(lsp: &[f32; LPC_ORD]) -> [u32; LPC_ORD]`. **See also:** `encode_lsps_delta_scalar`; tests `lsp_dim_nearest_level_q16_matches_the_float_version_across_a_dense_sweep` (`codec2_3200/quantise.rs`), `decode_energy_fixed_matches_decode_energy_on_every_valid_index` (`codec2_3200/quantise.rs`).

### `decode_lsps_delta_scalar_fixed` [@ANCHOR: decode_lsps_delta_scalar_fixed]

Rebuilds the ten LSPs in fixed point: it accumulates the Q16 hertz values of the levels and converts to Q23 radians once per dimension (`hz_q16 * rad_per_hz_q23 >> 16`).

| Argument | Type | Meaning |
|---|---|---|
| `indexes` | `&[u32; 10]` | The ten indexes, 0..=31 each. |

**Returns:** `[i64; 10]`, LSP frequencies in Q23 radians. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/quantise.rs`. **Signature:** `pub fn decode_lsps_delta_scalar_fixed(indexes: &[u32; LPC_ORD]) -> [i64; LPC_ORD]`. **See also:** `decode_lsps_delta_scalar`; test `lsp_dim_nearest_level_q16_matches_the_float_version_across_a_dense_sweep` (`codec2_3200/quantise.rs`).

## Decoder interpolation

### `interp_wo` [@ANCHOR: interp_wo]

Gives the interpolated half-frame its pitch. If the interpolated half is flagged voiced but both neighbours are unvoiced it is treated as unvoiced and gets the minimum pitch; otherwise it takes the midpoint of two voiced neighbours or whichever neighbour is voiced.

| Argument | Type | Meaning |
|---|---|---|
| `voiced0` | `bool` | Voicing flag of the interpolated half-frame. |
| `prev_wo` | `f32` | Pitch of the previous frame, radians per sample. |
| `prev_voiced` | `bool` | Whether the previous frame is voiced. |
| `next_wo` | `f32` | Pitch of the next frame. |
| `next_voiced` | `bool` | Whether the next frame is voiced. |
| `w0_min` | `f32` | The minimum pitch, used for unvoiced. |

**Returns:** `f32`, the pitch of the half-frame. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/interp.rs`. **Signature:** `pub fn interp_wo(voiced0: bool, prev_wo: f32, prev_voiced: bool, next_wo: f32, next_voiced: bool, w0_min: f32) -> f32`. **See also:** `interp_wo_fixed`; test `interpolate_lsp_fixed` (`codec2_3200/interp.rs`).

### `interp_energy` [@ANCHOR: interp_energy]

Interpolates the frame energy as the geometric mean `sqrt(prev * next)`, which is the midpoint in the decibel domain.

| Argument | Type | Meaning |
|---|---|---|
| `prev_e` | `f32` | Previous frame's energy, linear, positive. |
| `next_e` | `f32` | Next frame's energy, linear, positive. |

**Returns:** `f32`. **Errors:** none (a negative product gives NaN). **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/interp.rs`. **Signature:** `pub fn interp_energy(prev_e: f32, next_e: f32) -> f32`. **See also:** `interp_energy_fixed`; test `a_voiced_flag_flanked_by_two_unvoiced_neighbors_is_corrected_to_unvoiced` (`codec2_3200/interp.rs`).

### `interp_wo_fixed` [@ANCHOR: interp_wo_fixed]

`interp_wo` in Q23: the same decision table, with the midpoint of two voiced neighbours as `(prev + next) >> 1`.

| Argument | Type | Meaning |
|---|---|---|
| `voiced0` | `bool` | Voicing flag of the interpolated half-frame. |
| `prev_wo` | `i64` | Previous pitch in Q23. |
| `prev_voiced` | `bool` | Whether the previous frame is voiced. |
| `next_wo` | `i64` | Next pitch in Q23. |
| `next_voiced` | `bool` | Whether the next frame is voiced. |
| `w0_min` | `i64` | Minimum pitch in Q23. |

**Returns:** `i64`, pitch in Q23. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/interp.rs`. **Signature:** `pub fn interp_wo_fixed(voiced0: bool, prev_wo: i64, prev_voiced: bool, next_wo: i64, next_voiced: bool, w0_min: i64) -> i64`. **See also:** `interp_wo`; test `from_q23` (`codec2_3200/interp.rs`).

### `interp_energy_fixed` [@ANCHOR: interp_energy_fixed]

Computes the geometric mean of two Q23 energies as `exp2((log2 a + log2 b) / 2)` with the Q23 primitives `log2_q23` and `exp2_q23`. Both inputs must be positive.

| Argument | Type | Meaning |
|---|---|---|
| `prev_e` | `i64` | Previous energy in Q23, positive. |
| `next_e` | `i64` | Next energy in Q23, positive. |

**Returns:** `i64`, the geometric mean in Q23. **Errors:** panics in debug builds if either input is zero or negative (`log2_q23` is undefined there). **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/codec2_3200/interp.rs`. **Signature:** `pub fn interp_energy_fixed(prev_e: i64, next_e: i64) -> i64`. **See also:** `interp_energy`, `log2_q23`, `exp2_q23`; test `wo_interpolation_fixed_falls_back_to_the_floor_when_unvoiced` (`codec2_3200/interp.rs`).

## Spectral bridge numerics

### `extrapolate_amplitudes` [@ANCHOR: extrapolate_amplitudes]

Guesses the harmonic amplitudes above a decoded voiced sub-frame's own top harmonic, so the 16 kHz decode can fill the
4 to 8 kHz band. It fits `ln(a)` against harmonic frequency by ordinary least squares over the top `min(l, 16)` decoded
harmonics, clamps a rising slope to flat (`beta.min(0.0)`), and continues the line out to harmonic `l2 = min(2l, 160)`.
Nothing is added unless the bridge is enabled and the sub-frame is voiced. It is called by
`SpectralBridgeState::synthesize_subframe_sb`, the float 16 kHz decode path.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&Model` | The already decoded base model: `l` harmonics, amplitudes `a[1..=l]` (index 0 unused), fundamental `wo` in radians per sample at 8 kHz, and the `voiced` flag. |
| `enabled` | `bool` | The bridge switch (`SpectralBridgeState::enabled`); false returns the model's own harmonics unchanged. |

**Returns:** `([f32; MAX_AMP_SB + 1], usize)`: the extended amplitude array (`1..=l` copied from `model.a`, `l+1..=l2`
extrapolated, everything else 0) and `l2`. `l2 == model.l` when disabled, unvoiced, or `l` is already 80 or more.

**Errors:** none; it never returns a failure. Each fitted amplitude is floored at `1e-6` before the logarithm. If the
regression denominator is under `1e-9` (all frequencies equal) the fit falls back to a flat line at the mean log
amplitude. It slices `model.a[1..=l]` and so requires `l <= MAX_AMP` (80), which `Model::new` guarantees.

**Special concerns:** pure and allocation-free apart from the returned array; no I/O, locks or threads, safe on any
thread. Compiled only with the `std` feature (float path). It never transmits and has no radio side effect. Unvoiced
frames are deliberately skipped: the envelope-driven variant `extrapolate_amplitudes_from_envelope` handles them. The
extrapolated amplitudes are an invented guess, not recovered signal.

**Signature:** `pub fn extrapolate_amplitudes(model: &Model, enabled: bool) -> ([f32; MAX_AMP_SB + 1], usize)`

**See also:** tests `extrapolate_amplitudes_fixed_matches_the_float_version_within_tolerance`,
`extrapolated_amplitudes_continue_a_declining_trend_without_exceeding_the_known_top`, `a_flat_spectrum_extrapolates_flat_not_rising`,
`unvoiced_subframes_never_extrapolate_even_when_enabled`, `extrapolation_never_extends_past_max_amp_sb`;
`extrapolate_amplitudes_fixed`.
*(Reference: `src/codec2_3200/spectral_bridge.rs`)*

### `freq_hz_fixed` [@ANCHOR: freq_hz_fixed]

The frequency of harmonic `m` in whole Hz, `m * wo * 4000 / pi`, rounded to the nearest integer (4000/pi is
`SAMPLE_RATE / TAU` at 8 kHz). `extrapolate_amplitudes_fixed` uses it as the regression's `x`. Keeping `x` a plain
integer of at most 8000 (not a Q23 value) keeps the sums `sum_xx` and `sum_xy` inside `i64` with no widening.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `usize` | Harmonic number, 1 to `MAX_AMP_SB` (160). |
| `wo_q23` | `i64` | Fundamental in radians per sample, Q23 (`ModelFixed::wo`). |

**Returns:** `i64`, the frequency in integer Hz. It is computed as `m * wo_q23` times the Q23 constant `SB_HZ_PER_RAD_Q23`
(10680707072, which is 4000/pi in Q23), with a round-to-nearest shift by 23 twice (the product to Q23 Hz, then to
integer Hz).

**Errors:** none. The product is formed in `i128`, so there is no overflow for any valid `m` and `wo`.

**Special concerns:** private, pure, no allocation, no locks, no I/O. It is on the fixed-point (no floating point) path.

**Signature:** `fn freq_hz_fixed(m: usize, wo_q23: i64) -> i64`

**See also:** test `extrapolate_amplitudes_fixed_matches_the_float_version_within_tolerance`, which compares it against
the float closure; `extrapolate_amplitudes_fixed`.

### `spectral_bridge_div_round_i128` [@ANCHOR: spectral_bridge_div_round_i128]

Divides an `i128` by a positive divisor, rounding to nearest with ties away from zero. It serves the two divisions of
the least-squares fit in `extrapolate_amplitudes_fixed` (`beta`, `alpha`) and the mean computations of
`extrapolate_amplitudes_from_envelope_fixed`. Its source name is `div_round_i128` in `spectral_bridge.rs`; the lpc module
has its own copy under another anchor, kept as a local helper by this project's convention for small per-module helpers.

| Argument | Type | Meaning |
|---|---|---|
| `n` | `i128` | Numerator, any sign. |
| `d` | `i128` | Divisor, must be greater than 0 (an OLS variance sum `n*sum_xx - sum_x^2` or a harmonic count). |

**Returns:** `i64`, `(n + d/2) / d` for `n >= 0` and `(n - d/2) / d` otherwise, truncated division. The result is cast
with `as i64`, so a quotient beyond `i64` would wrap (not reachable with the fit's magnitudes).

**Errors:** a divisor of 0 panics (integer division by zero); `d <= 0` fails a `debug_assert` in debug builds and gives a
wrong rounding in release builds. Callers guard with `denom != 0` and positive counts.

**Special concerns:** private and pure; no allocation, locks or I/O.

**Signature:** `fn div_round_i128(n: i128, d: i128) -> i64`

**See also:** test `div_round_i128_rounds_to_nearest_with_ties_away_from_zero` (`7/2 -> 4`, `-7/2 -> -4`, exact
quotients untouched); `extrapolate_amplitudes_fixed`.

### `extrapolate_amplitudes_fixed` [@ANCHOR: extrapolate_amplitudes_fixed]

The integer twin of `extrapolate_amplitudes`: the same least-squares fit in base-2 logarithms. Log2 amplitude `y` stays
Q23 (the output format of `log2_q23`), so the slope `beta` comes out in Q23 log2 amplitude per Hz, and `beta * x` for an
integer Hz `x` needs no rescale. The slope is clamped non-rising, and each new harmonic is `exp2_q23(alpha + beta * x)`.
Base 2 instead of natural log only rescales both `alpha` and `beta` by `ln 2`, which cancels. It is called by
`SpectralBridgeStateFixed::synthesize_subframe_sb_fixed`.

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&ModelFixed` | Decoded base model: `l`, Q23 amplitudes `a[1..=l]`, Q23 `wo`, `voiced`. |
| `enabled` | `bool` | The bridge switch; false returns the harmonics unchanged. |

**Returns:** `([i64; MAX_AMP_SB + 1], usize)`: Q23 amplitudes (`1..=l` copied, `l+1..=l2` extrapolated) and `l2 =
min(2l, 160)` when enabled and voiced, otherwise `model.l`.

**Errors:** none returned. Each input amplitude is floored at 1 (one Q23 unit) before `log2_q23`. A zero regression
denominator falls back to a flat fit at the mean log amplitude. A `debug_assert` fires in debug builds if `beta * x`
leaves `i64`; the sums themselves are plain `i64` and are not expected to overflow at the measured magnitudes.

**Special concerns:** pure, allocation-free, no floating point, no locks, no I/O, safe on any thread. Voiced only, as in
the float version; the envelope-driven bridge (`extrapolate_amplitudes_from_envelope_fixed`) covers unvoiced frames.

**Signature:** `pub(crate) fn extrapolate_amplitudes_fixed(model: &ModelFixed, enabled: bool) -> ([i64; MAX_AMP_SB + 1], usize)`

**See also:** tests `extrapolate_amplitudes_fixed_matches_the_float_version_within_tolerance`,
`extrapolation_fixed_never_extends_past_max_amp_sb`; `freq_hz_fixed`, `spectral_bridge_div_round_i128`.

### The envelope-driven high band (`Decoder::decode_16k`, 2026-11-07)

#### `envelope_slope_ln_per_hz` [@ANCHOR: envelope_slope_ln_per_hz]

**Purpose.** The slope of the decoded envelope `1/|A(w)|` across 2 to 4 kHz: the guess for how the spectrum continues
above 4 kHz.

```rust
pub fn envelope_slope_ln_per_hz(aw: &[Complex32]) -> f32
```

| Argument | Type | Meaning |
|---|---|---|
| `aw` | `&[Complex32]` | The LPC analysis filter's spectrum `A(w)`, bins of 15.625 Hz from 0 Hz (`envelope::compute_harmonic_amplitudes` returns 257 of them). Borrowed. |

**Returns.** Natural-log amplitude per Hz: the least-squares slope of `ln(1/|A|)` over the bins from 2000 Hz to the
last, clamped to at most 0 (a rising envelope continues flat). 0 when fewer than two bins lie above 2 kHz or the fit is
degenerate. **Special concerns.** Pure, no allocation, `std` only. About 129 bins of arithmetic.

#### `extrapolate_amplitudes_from_envelope` [@ANCHOR: extrapolate_amplitudes_from_envelope]

**Purpose.** The amplitudes of the harmonics added above 4 kHz.

```rust
pub fn extrapolate_amplitudes_from_envelope(model: &Model, slope_ln_per_hz: f32, enabled: bool) -> ([f32; MAX_AMP_SB + 1], usize)
```

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&Model` | The decoded sub-frame: `wo`, `l`, `a[1..=l]`, `voiced` (either). |
| `slope_ln_per_hz` | `f32` | From `envelope_slope_ln_per_hz`; a positive value is treated as 0. |
| `enabled` | `bool` | `SpectralBridgeState::enabled`. |

**Returns.** `(a_ext, l2)`: `a_ext[1..=l]` is `model.a`, `a_ext[l+1..=l2]` continues `ln a` from the mean log amplitude
of the top `min(l, 16)` harmonics, at their mean frequency, along the slope; `l2 = min(2l, 160)`, or `l` when disabled.
Never above the anchor level. **Special concerns.** Pure, `std` only.

#### `SpectralBridgeState::synthesize_subframe_sb_from_envelope` [@ANCHOR: SpectralBridgeState::synthesize_subframe_sb_from_envelope]

**Purpose.** One 10 ms sub-frame at 16 kHz with the envelope-driven high band; `Decoder::decode_16k` calls it per
sub-frame.

```rust
pub fn synthesize_subframe_sb_from_envelope(&mut self, model: &Model, aw: &[Complex32]) -> [i16; N_SAMP_SB]
```

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&Model` | The base decode's sub-frame, after its own synthesis set `phi[1..=l]` (reused unchanged). |
| `aw` | `&[Complex32]` | That sub-frame's LPC spectrum. |

**Returns.** 160 samples at 16 kHz. Harmonics `1..=l` are the base decode's; added voiced harmonics follow the voiced
excitation phase, added unvoiced ones take a random phase from the bridge's own generator (the 8 kHz output's random
sequence is untouched). With `enabled` false it gives exactly `synthesize_subframe_sb`'s output (tested).
**Special concerns.** Mutates the bridge's overlap-add buffer, phase track and generator; one 1024-point inverse FFT.

#### `SpectralBridgeState::synthesize_extended` [@ANCHOR: SpectralBridgeState::synthesize_extended]

Private. The synthesis both entry points share: places harmonics `1..=l2` in the 1024-point spectrum (decoded ones as
`phi * a`, added ones voiced or noise phase as above), mirrors it, inverse-transforms, windows, overlap-adds and applies
the output limiter. `a_ext` must hold `l2` amplitudes; `l2` at most 160.

### The envelope-driven high band, fixed point (`DecoderFixed::decode_16k_fixed`, 2026-11-07)

#### `envelope_slope_log2_per_bin_fixed` [@ANCHOR: envelope_slope_log2_per_bin_fixed]

**Purpose.** The integer `envelope_slope_ln_per_hz`.

```rust
pub(crate) fn envelope_slope_log2_per_bin_fixed(ak_q23: &[i64; LPC_ORD + 1], scratch: &mut FftScratch) -> i64
```

| Argument | Type | Meaning |
|---|---|---|
| `ak_q23` | `&[i64; 11]` | The sub-frame's LPC coefficients, Q23 (`lpc::lsp_to_lpc_fixed`). |
| `scratch` | `&mut FftScratch` | Work buffers for the 512-point transform; overwritten. |

**Returns.** The least-squares slope of `log2(1/|A|)` (computed as `-log2_q23(|A|^2 + 1e-6)/2`) against the bin index
over bins 128 to 256 (2 to 4 kHz, 15.625 Hz each), as Q23 log2 amplitude per bin, clamped to at most 0; 0 for a
degenerate fit. Sums in `i128`, so no overflow for any coefficients. **Special concerns.** Integer only; feature
`codec2_16k_bridge`; one fixed-point FFT, the cost the 16 kHz path adds per sub-frame. Matches the float slope within
0.025 dB/kHz on 400 decoded envelopes (test: `the_fixed_envelope_slope_matches_the_float_one`).

#### `extrapolate_amplitudes_from_envelope_fixed` [@ANCHOR: extrapolate_amplitudes_from_envelope_fixed]

```rust
pub(crate) fn extrapolate_amplitudes_from_envelope_fixed(model: &ModelFixed, slope_q23_per_bin: i64, enabled: bool) -> ([i64; MAX_AMP_SB + 1], usize)
```

| Argument | Type | Meaning |
|---|---|---|
| `model` | `&ModelFixed` | The decoded sub-frame: `k_q23` (bins per harmonic, Q23), `l`, `a[1..=l]` (Q23), voiced or not. |
| `slope_q23_per_bin` | `i64` | From `envelope_slope_log2_per_bin_fixed`; a positive value is treated as 0. |
| `enabled` | `bool` | `SpectralBridgeStateFixed::enabled`. |

**Returns.** `(a_ext, l2)`: `a_ext[1..=l]` copied, `a_ext[l+1..=l2]` = `exp2_q23(y0 + slope * (m * k_q23 - x0))`, where
`y0` and `x0` are the mean `log2_q23` amplitude and mean bin position of the top `min(l, 16)` harmonics; `l2 =
min(2l, 160)`, or `l` when disabled or `l` is 0. Integer only. Within 0.0001 dB of the float version (test:
`the_fixed_envelope_extrapolation_matches_the_float_one`).

#### `SpectralBridgeStateFixed::synthesize_subframe_sb_from_envelope_fixed` [@ANCHOR: SpectralBridgeStateFixed::synthesize_subframe_sb_from_envelope_fixed]

```rust
pub(crate) fn synthesize_subframe_sb_from_envelope_fixed(&mut self, model: &ModelFixed, slope_q23_per_bin: i64) -> [i16; N_SAMP_SB]
```

One 10 ms sub-frame at 16 kHz with the envelope-driven band above 4 kHz; `DecoderFixed::decode_16k_fixed` calls it per
sub-frame with the slope of that sub-frame's coefficients. `model` must have been through the base synthesis's
preparation (`prepare_subframe_fixed`), which sets `phi[1..=l]`. With `enabled` false the output equals
`synthesize_subframe_sb_fixed`'s (tested). Mutates the bridge's overlap-add buffer, phase track and its own random
generator (`rng`, seeded `0x5B1D6E`), never the base synthesis's.

#### `SpectralBridgeStateFixed::synthesize_extended_fixed` [@ANCHOR: SpectralBridgeStateFixed::synthesize_extended_fixed]

Private. The synthesis both fixed entry points share: decoded harmonics as `phi * a`, added voiced ones with the voiced
excitation phase (`phi0 * m`), added unvoiced ones with a random phase (`synthesis::next_rand_fixed`), one 1024-point
sparse inverse transform, Parzen window and overlap-add. `a_ext` must hold `l2` amplitudes, `l2` at most 160.

## Synthesis internals

### `make_synthesis_window` [@ANCHOR: make_synthesis_window]

Builds the 160-sample (`SAMPLES_PER_FRAME`) overlap-add window that `SynthesisState` applies to each 10 ms inverse-FFT
block. It is a trapezoid ramping up over the 80 samples around sample 40 (`N_SAMP/2`) and down over the 80 samples
around sample 120 (`3*N_SAMP/2`); for the codec's constants (`TW = 40`, `N_SAMP = 80`) the flat top has zero length, so
it is a triangle peaking at exactly 1.0 at sample 80. Adjacent frames overlap by 80 samples so the two windows sum to 1.

**Arguments:** none (it reads the constants `N_SAMP`, `TW`, `SAMPLES_PER_FRAME`).

**Returns:** `[f32; SAMPLES_PER_FRAME]`, zero outside the ramps and between 0 and 1 inside them.

**Errors:** none. The `take`/`skip` bounds are clamped with `min` and `saturating_sub`, so no index can leave the array.

**Special concerns:** pure, called once when a `SynthesisState` is built (and by `tables_gen.rs` when the fixed table is
generated). `std` feature only. No locks, I/O or side effects.

**Signature:** `pub(crate) fn make_synthesis_window() -> [f32; SAMPLES_PER_FRAME]`

**See also:** test `synthesis_window_peaks_at_1_in_the_middle_and_tapers_toward_0_at_both_ends`; the 16 kHz copy
`make_synthesis_window_sb`.
*(Reference: `src/codec2_3200/synthesis.rs`)*

### `next_rand` [@ANCHOR: next_rand]

A xorshift32 generator (shifts 13, 17, 5) that returns a uniform phase angle in `[0, 2*pi)`. The synthesis uses it to
randomise the phase of unvoiced harmonics and of quiet harmonics in voiced frames (`postfilter`). It need not match the
reference codec's generator, because the value is a synthesis detail that is never transmitted.

| Argument | Type | Meaning |
|---|---|---|
| `state` | `&mut u32` | Generator state, updated in place. Must be non-zero: zero is a fixed point and always yields 0.0. The decoders seed it with `0xC0FFEE`; the spectral bridge uses `0x5B_1D6E`. |

**Returns:** `f32` angle in radians, `(state >> 8) / 2^24 * TAU`, always below `TAU`.

**Errors:** none.

**Special concerns:** each decoder holds its own state (never shared), so output is deterministic per decoder instance;
no locks, I/O or allocation. `std` feature only. Not cryptographic.

**Signature:** `pub(crate) fn next_rand(state: &mut u32) -> f32`

**See also:** test `next_rand_produces_values_spread_across_the_full_tau_range`; `next_rand_fixed`, `postfilter_step`.

### `next_rand_fixed` [@ANCHOR: next_rand_fixed]

The same xorshift32 state update as `next_rand`, returning the raw 32-bit state word as a binary angle (one turn is
`1 << 32`, the phase format of `sin_cos_q23`). Because the raw word is already uniform over its full range, no scaling is
needed. The fixed and float decoders hold independent state; what matters for comparing decoded audio is that this draws
the same number of values at the same points of the algorithm as the float path, not that the angles are equal.

| Argument | Type | Meaning |
|---|---|---|
| `state` | `&mut u32` | Generator state, updated in place; must be non-zero (zero stays zero). Seeded `0xC0FFEE`. |

**Returns:** `u32`, the new state, interpreted as a turn fraction.

**Errors:** none.

**Special concerns:** pure apart from the state update; available without `std`; no locks, I/O or allocation.

**Signature:** `pub(crate) fn next_rand_fixed(state: &mut u32) -> u32`

**See also:** test `decoder_fixed_matches_the_real_reference_decoder_on_a_real_captured_synthetic_signal_bitstream`
(`codec2_3200/mod.rs`); `next_rand`, `postfilter_step_fixed`.

### `phase_increment_q32` [@ANCHOR: phase_increment_q32]

Converts the voiced excitation's per-sub-frame phase advance, `wo * N_SAMP` (`N_SAMP = 80` samples), into a 32-bit turn
fraction for the fixed synthesis. It divides by `2*pi` in Q23 with rounding; `wo_q23` and `pi_q23()` share Q23 scaling, so
the scale cancels. The final mask to 32 bits keeps only the fractional turn: whole turns are discarded, which is correct
because only the angle modulo one turn matters downstream.

| Argument | Type | Meaning |
|---|---|---|
| `wo_q23` | `i64` | Fundamental in radians per sample, Q23, positive (`ModelFixed::wo`). |

**Returns:** `u32`, the phase increment in turns (`1 << 32` is a full turn), `round(wo*80/(2*pi) * 2^32) mod 2^32`.

**Errors:** none; the product is formed in `i128`. It divides by `2 * pi_q23()`, a non-zero constant.

**Special concerns:** pure, no allocation, locks or I/O. Called by `synthesize_phase_fixed` (the base
decode) and by the fixed spectral bridge, so both advance the excitation phase once per sub-frame from the same `wo`.

**Signature:** `pub(crate) fn phase_increment_q32(wo_q23: i64) -> u32`

**See also:** test `decoder_fixed_matches_the_real_reference_decoder_on_a_real_captured_synthetic_signal_bitstream`;
`pi_q23`, `next_rand_fixed`.

### `postfilter_step` [@ANCHOR: postfilter_step]

The pure decision logic of the voiced postfilter: no random numbers and no model mutation. It computes the mean
harmonic energy in dB, `10*log10(sum(a^2)/l)` (expressed through `log2`). On an unvoiced frame whose energy is under
`BG_THRESH` (40 dB) it updates the background-noise estimate with `bg*(1-0.1) + e_db*0.1` (`BG_BETA`); on a voiced frame it
flags every harmonic whose amplitude is below the background plus `BG_MARGIN` (6 dB). `postfilter` then randomises the
phase of the flagged harmonics.

| Argument | Type | Meaning |
|---|---|---|
| `voiced` | `bool` | Whether the sub-frame is voiced. |
| `l` | `usize` | Harmonic count, at least 1 (the float divide by `l` gives `inf` at 0, which no branch acts on). |
| `a` | `&[f32; MAX_AMP + 1]` | Harmonic amplitudes, indices `1..=l` read. |
| `bg_est` | `f32` | Current background estimate in dB. |
| `log2`, `exp2` | `Fn(f32) -> f32` | The log-domain operations, injected so tests can swap the LUTs for plain `f32::log2`/`exp2`. |

**Returns:** `(f32, [bool; MAX_AMP + 1])`: the updated `bg_est` and, for a voiced frame, which harmonics `1..=l` should
get random phase (all `false` for an unvoiced frame).

**Errors:** none.

**Special concerns:** pure and allocation-free; no locks or I/O. `std` feature only. It decides only how audio sounds and
has no radio side effect. The validation shape follows `CODEC2_MOD_FIXED_POINT_PLAN.md` (a real temporal replay).

**Signature:** `pub(crate) fn postfilter_step<L: Fn(f32) -> f32, E: Fn(f32) -> f32>(voiced: bool, l: usize, a: &[f32; MAX_AMP + 1], bg_est: f32, log2: L, exp2: E) -> (f32, [bool; MAX_AMP + 1])`

**See also:** test `postfilter_step_fixed_matches_postfilter_step_across_a_real_temporal_replay`; `postfilter_step_fixed`.

### `postfilter_step_fixed` [@ANCHOR: postfilter_step_fixed]

The Q23 version of `postfilter_step`, using `log2_q23` and `exp2_q23` directly. Energy, background estimate and the
returned estimate are all Q23 dB-domain values; the EMA update and the voiced threshold use the Q23 constants
(`SYNTH_TEN_OVER_LOG2_10_Q23`, `SYNTH_LOG2_10_OVER_20_Q23`, the BG constants). The divisor `l` is clamped to at least 1
(`l.max(1)`) so the integer division cannot trap on `l == 0`, which no real decode path produces (`l >= 10`).

| Argument | Type | Meaning |
|---|---|---|
| `voiced` | `bool` | Whether the sub-frame is voiced. |
| `l` | `usize` | Harmonic count. |
| `a` | `&[i64; MAX_AMP + 1]` | Q23 harmonic amplitudes, indices `1..=l` read. |
| `bg_est` | `i64` | Background estimate, Q23. |

**Returns:** `(i64, [bool; MAX_AMP + 1])`: the new Q23 estimate and the per-harmonic randomise flags (empty for unvoiced).

**Errors:** none; at `l == 0` the sum is empty and the result has no flags (tested). Squares use `i128`.

**Special concerns:** pure, no floating point, no allocation, locks or I/O. Called by `postfilter_fixed`.

**Signature:** `pub(crate) fn postfilter_step_fixed(voiced: bool, l: usize, a: &[i64; MAX_AMP + 1], bg_est: i64) -> (i64, [bool; MAX_AMP + 1])`

**See also:** test `postfilter_step_fixed_matches_postfilter_step_across_a_real_temporal_replay`; `postfilter_step`.

## Analysis windows

### `make_analysis_window` [@ANCHOR: make_analysis_window]

Builds the time-domain LPC analysis window: a 279-sample (`NW`) Hann taper, `0.5 - 0.5*cos(2*pi*j/(NW-1))`, centred in the
320-sample (`M_PITCH`) history buffer and zero outside samples 21 to 299 (`analysis_span`). The whole window is scaled by
`1 / sqrt(sum(w^2) * 512)` (`FFT_ENC = 512`), the normalisation the autocorrelation-based LPC analysis expects.

**Arguments:** none (constants `M_PITCH`, `NW`, `FFT_ENC`).

**Returns:** `[f32; M_PITCH]`.

**Errors:** none.

**Special concerns:** pure, computed with `f32` cosines, `std` feature only. It is used when an encoder is built
(the 1600 bit/s encoder, `EncoderMbe`, `floating_reference::Encoder`) and by `tables_gen.rs`, which quantises it to the
committed Q30 table. No locks or I/O.

**Signature:** `pub fn make_analysis_window() -> [f32; M_PITCH]`

**See also:** test `window_is_zero_outside_its_centered_support`; `make_analysis_window_fixed`, `analysis_span`.
*(Reference: `src/codec2_3200/window.rs`)*

### `make_analysis_window_fixed` [@ANCHOR: make_analysis_window_fixed]

Returns the same window as the committed Q30 table `tables::WINDOW_ANALYSIS_Q30`: 30 fractional bits and no integer
bits, since measured values never exceed about 0.0044 (`0.0044 * 2^30` is about 4.7e6, far inside `i32`). The Hann `cos()`
evaluation happens offline, so no floating point runs at encode time. The fixed encoders multiply samples by the table
directly (`sn * W >> 7` gives the Q8.23 the autocorrelation expects); this accessor is called inside the crate only by
tests (the check against the float window, and the 1600 bit/s float-boundary reference encoder).

**Arguments:** none.

**Returns:** `[i32; M_PITCH]` by value (a copy of the table); exactly zero outside `analysis_span`.

**Errors:** none.

**Special concerns:** const data, no allocation, locks or I/O; available without `std`.

**Signature:** `pub fn make_analysis_window_fixed() -> [i32; M_PITCH]`

**See also:** tests `make_analysis_window_fixed_matches_the_real_float_window_within_quantization_noise` and
`both_analysis_windows_are_exactly_zero_outside_the_analysis_span`; `make_analysis_window`.

### `analysis_span` [@ANCHOR: analysis_span]

**Purpose.** Where the analysis window is non-zero, so the encoders window and correlate only that span.

```rust
pub const ANALYSIS_SPAN: core::ops::Range<usize> = 21..300; // M_PITCH/2 - NW/2 .. + NW
```

**Meaning.** Samples 21 to 299 of the 320-sample history. Outside it both windows (`make_analysis_window`, the Q30
table) are exactly zero (tested), so every windowed sample there is zero and adds nothing to the autocorrelation:
restricting `EncoderFixed::lpc_fields` and `floating_reference::Encoder::encode` to it is bit-exact (each skipped term
is an exact zero; in `f32` adding a signed zero changes no sum) and saves about 13 percent of the multiply-accumulates.
The golden hashes in `tests/integration/codec2_3200_encoder_golden_hash.rs` were measured before the change and still hold.
Codec2-mod made the same change in September 2026 (`W_START`/`W_END`); this is our own implementation of the idea.
Used by: `EncoderFixed::lpc_fields`, `floating_reference::Encoder::encode`.

## Codec2 3200 LPC analysis (`src/codec2_3200/lpc.rs`)

### Autocorrelation and white noise correction

`[@ANCHOR: autocorrelate_fixed]` computes the eleven autocorrelation lags `R[0..=10]` of the windowed frame
`wn_q` (Q8.23, `i32`). For each lag `j` it sums `wn[i] * wn[i+j]` over the `len - j` overlapping samples; each product is
formed in `i64` and shifted right by 23 *before* it is added (an arithmetic shift, so it floors), which keeps `R` in Q8.23
and the running sum far inside `i64`. A frame shorter than `LPC_ORD` samples would underflow the loop bound, so callers
always pass the full 320-sample frame.

`[@ANCHOR: apply_white_noise_correction_fixed]` implements the standard "white noise correction" (Rabiner and Schafer,
1978): it replaces `R[0]` by `R[0] + R[0]/1000` (a 0.1 % noise floor, about 30 dB below the signal) and leaves
`R[1..]` alone. The division is exact integer division by the literal 1000, rounded to nearest, half away from zero. It
bounds how small the Levinson prediction error can become on very well predicted frames, which is what makes the
recursion's `1/e` division fragile. An all-zero `R` stays all-zero. The caller must apply it before the integer Levinson
entry points.

### Levinson-Durbin recursion

`[@ANCHOR: levinson_durbin_fixed]` is the historical `f32`-in entry point: it runs `levinson_durbin_fixed_core` on an
`f32` autocorrelation and converts the Q8.23 result back to `f32` coefficients (`a[0]` is 1.0). It debug-asserts
`R[0] > 0`. The production encoder uses the integer-input entry points in the same file instead; this one is kept as the
bridge to the floating reference and is what the divergence tests compare against `levinson_durbin`.

`[@ANCHOR: levinson_durbin_fixed_core]` normalizes the `f32` autocorrelation by `R[0]` (`r[j]/r[0]`, quantized to Q8.40
with `f32_to_q64`), then calls the shared recursion. It returns the Q8.23 coefficients and, per iteration, whether the
`|k| > 1` safety clamp fired; the tests use that flag to tell expected clamp-boundary divergence from real arithmetic bugs.

`[@ANCHOR: levinson_durbin_fixed_from_integer_r]` is the production entry point for a caller that already holds the autocorrelation as
integers (the Q8.23 output of `autocorrelate_fixed`, after white-noise correction, which the caller must have applied). It
normalizes with `r0_normalize_fixed`, runs the shared recursion, and returns both the `f32` coefficients (the established output
boundary) and the integer Q8.23 coefficients, so a caller that wants to stay in fixed point (`EncoderFixed` feeds them straight
into `lpc_energy_fixed`, `apply_bw_gamma_fixed` and `lpc_to_lsp_from_integer_ak`) simply uses the second element. Its integer-only
sibling `levinson_durbin_q23_from_integer_r` returns just the Q8.23 coefficients and builds without floating point.

`[@ANCHOR: levinson_durbin_fixed_core_from_r_norm]` is the recursion proper, on an already normalized `r_norm_q`
(Q8.40, `r_norm[0]` taken as exactly 1.0 and never read). For `i = 1..=10` it forms the numerator
`r[i] + sum(a_prev[j] * r[i-j])`, the reflection coefficient `k = -numerator / e` (rounded integer division), snaps `k`
to zero when `|k| > 1.0` (the same clamp as the float reference), updates `a[j] = a_prev[j] + k * a_prev[i-j]` and
`e *= (1 - k^2)`. If `e` has reached exactly zero (a previous `k` of exactly +/-1) or the numerator is zero, `k` is set to
zero instead of dividing, so the function never traps on a division by zero. The Q8.40 result is rounded to Q8.23 at the end.

`[@ANCHOR: r0_normalize_fixed]` turns an integer autocorrelation `r_q` (any Q format) into `r_norm_q[j] = R[j] * 2^40 /
R[0]` with a rounded 128-bit division. If `R[0] <= 0` (a silent frame) it returns `[1.0, 0, 0, ...]` instead of dividing,
which makes the recursion return the identity filter `a = [1, 0, ..., 0]`. The caller must have applied white noise
correction first; the validation of this path assumes it.

`[@ANCHOR: rshift_round]` is `x >> n` rounded to nearest (add half, then shift). Plain `>>` floors and its bias, repeated
over ten iterations, produced a measurable coefficient error on the worst corpus frame. `n = 0` returns `x`. The
Levinson core uses it for the final Q8.40 to Q8.23 conversion.

### Levinson-Durbin recursion

#### `q_mul` [@ANCHOR: q_mul]

Multiplies two Q8.40 numbers for the Levinson-Durbin recursion: the 128-bit product plus half a unit (`1 << 39`), shifted
right by 40, so the result is rounded to nearest. `div_round_i128` (described in the codec2_3200 story) is its
division counterpart. Operands up to 48 bits make the product too wide for `i64`, hence `i128`.

| Argument | Type | Meaning |
|---|---|---|
| `a`, `b` | `i64` | Q8.40 operands (`LEVINSON_FRAC_BITS` = 40). |

**Returns:** `i64`, `(a*b + 2^39) >> 40`, Q8.40.

**Errors:** none returned; a `debug_assert` fires in debug builds if the narrowed result leaves `i64` (the recursion's
quantities stay near 77 at most). In release the cast would wrap.

**Special concerns:** private, pure, no allocation, locks or I/O. Called only from the recursion core (numerator sum,
coefficient update, `1 - k^2`, `e *= ...`).

**Signature:** `fn q_mul(a: i64, b: i64) -> i64`

**See also:** test `white_noise_correction_measurably_improves_the_worst_case_amplification_margin` (exercises the
recursion); `rshift_round`.

### Q-format conversion helpers

#### `dequantize_coef_q23` [@ANCHOR: dequantize_coef_q23]

Converts Q8.23 LPC coefficients to `f32` by dividing each by 2^23: the "integer core, float boundary" conversion, exposed
so a caller in another module can reach the float representation without access to the crate-private `COEF_FRAC_BITS`.

| Argument | Type | Meaning |
|---|---|---|
| `a_q23` | `&[i64; LPC_ORD + 1]` | Eleven Q8.23 coefficients, `a[0]` = 1.0 (`1 << 23`). |

**Returns:** `LpcCoeffs` (`[f32; 11]`), `a_q23[i] / 2^23`.

**Errors:** none.

**Special concerns:** pure, no allocation, locks or I/O; used by `levinson_durbin_fixed_from_integer_r` for its
float return value. `std` feature only.

**Signature:** `pub fn dequantize_coef_q23(a_q23: &[i64; LPC_ORD + 1]) -> LpcCoeffs`

**See also:** test `dequantize_coef_q23_divides_by_two_to_the_23`.

#### `f32_to_q` [@ANCHOR: f32_to_q]

Converts an `f32` to a signed fixed-point `i32` with a given number of fractional bits: multiply by `2^frac_bits` in
`f64`, round half away from zero (`f64::round`), cast. The `as i32` cast saturates, so a format wider than 31 bits cannot
be held (use `f32_to_q64`); NaN becomes 0.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `f32` | Value to convert. |
| `frac_bits` | `u32` | Fractional bits (23 for coefficients, 29 for the Chebyshev `x`); under 63 so the shift fits. |

**Returns:** `i32`, `round(x * 2^frac_bits)`, saturated.

**Errors:** none.

**Special concerns:** private, pure, no allocation, locks or I/O; `std` feature only (float boundary). Used to quantise
the Chebyshev coefficients and `x` in the LSP root search.

**Signature:** `fn f32_to_q(x: f32, frac_bits: u32) -> i32`

**See also:** test `f32_to_q_rounds_half_away_from_zero_and_saturates_at_i32`; `f32_to_q64`.

#### `f32_to_q64` [@ANCHOR: f32_to_q64]

The same conversion with an `i64` result, needed for the Q8.40 format of the Levinson recursion: even a value in
`[-1, 1]` at 40 fractional bits reaches 2^40, which overflows `i32`. An earlier version narrowed first (`f32_to_q ... as
i64`), which saturated every normalised autocorrelation entry to `i32::MAX`/`MIN` and caused coefficient errors up to 5.9
(caught by the Levinson divergence test). NaN converts to 0, which the silent-frame path relies on.

| Argument | Type | Meaning |
|---|---|---|
| `x` | `f32` | Value to convert, typically `r[j]/r[0]`. |
| `frac_bits` | `u32` | Fractional bits, 40 for the Levinson recursion. |

**Returns:** `i64`, `round(x * 2^frac_bits)`, half away from zero, saturating at the `i64` limits.

**Errors:** none.

**Special concerns:** private, pure, no allocation, locks or I/O; `std` feature only. Called by
`levinson_durbin_fixed_core` to normalise `f32` autocorrelations.

**Signature:** `fn f32_to_q64(x: f32, frac_bits: u32) -> i64`

**See also:** test `f32_to_q64_holds_a_40_bit_format_and_maps_nan_to_zero`; `f32_to_q`.

### LPC to LSP conversion

The ten LSPs are the roots, in `x = cos(omega)`, of the symmetric and antisymmetric polynomials `P` and `Q` built from
the coefficients (Sugamura and Itakura 1981). They interleave, so the search takes the roots alternately from `P` and `Q`,
each time starting just below the previous root.

`[@ANCHOR: build_p_q_fixed]` builds the six Chebyshev-basis coefficients of `P` and `Q` from Q8.23 `a_q23`: with
`p[0] = q[0] = 1`, `p[i] = a[i] + a[11-i] - p[i-1]` and `q[i] = a[i] - a[11-i] + q[i-1]` for `i = 1..=5`, then the first
five entries of each doubled. It is pure addition, so no precision is lost; results are narrowed to `i32` (the
coefficients stay under 128 in magnitude, which is why Q8.23 fits).

`[@ANCHOR: cheb_poly_eval_fixed_core]` evaluates `sum coef[5-i] * T_i(x)` for a real `x` given as `f32` against Q8.23
coefficients, by quantizing `x` to Q2.29 and running the Chebyshev three-term recurrence in the integer helper. Only the
sign of the result is used by the root search. It exists so the coefficients are quantized once per search rather than per
candidate `x`.

`[@ANCHOR: find_next_root_from_q23]` walks `x` downward from `x_start` in steps of 0.01 until the polynomial changes
sign between two neighbours, then bisects that bracket six times and returns the midpoint of the last bisection (about
0.00016 accurate). It returns `None` if no sign change is found before `x < -1`. It is `pub(crate)` because the float
reference's own `find_next_root` calls it.

`[@ANCHOR: lpc_to_lsp_from_integer_ak]` converts Q8.23 coefficients to ten LSP frequencies in radians (`f32`, ascending
from the first root near `x = 1`). It builds `P`/`Q`, finds each root with `find_next_root_from_q23` and converts it with
`acos_lut_fixed`; it returns `None` if any of the ten roots is not found. The all-integer form of the same step is
`lpc_to_lsp_q23_from_integer_ak`.

### LPC to LSP conversion

#### `acos_lut_table_q23` [@ANCHOR: acos_lut_table_q23]

Returns the 4097-entry table of `acos(i/4096)` for `i` in `0..=4096`, in Q23, the input of the linear interpolation in
`acos_lut_q23`. It is generated into `tables.rs` (`LPC_ACOS_LUT_Q23`), entries within one unit of the exact value, with
`acos(0) = pi/2` and `acos(1) = 0`, so there is no runtime construction cost.

**Arguments:** none.

**Returns:** `&'static [i32; 4097]` (`ACOS_LUT_SIZE = 2^12 + 1`).

**Errors:** none.

**Special concerns:** read-only static data; thread-safe, no allocation or locks. Private, `std` feature only.

**Signature:** `fn acos_lut_table_q23() -> &'static [i32; ACOS_LUT_SIZE]`

**See also:** test `acos_lut_table_q23_holds_acos_of_i_over_4096`; `acos_lut_fixed`.

#### `pi_q23` [@ANCHOR: pi_q23]

Pi in Q23: 26353590, the `f32` value of pi quantised (one unit above `round(pi * 2^23)` because `f32::PI` is slightly
high). It is a `const fn` for use wherever a constant is needed: the reflection point of `acos_lut_q23` (`acos(-x) = pi -
acos(x)`), the upper limit of `cos_q23`'s angle domain, and the `2*pi` of `phase_increment_q32` and the envelope code.

**Arguments:** none.

**Returns:** `i64`, `tables::LPC_PI_Q23`.

**Errors:** none.

**Special concerns:** constant, no side effects, safe anywhere; available without `std`.

**Signature:** `pub(crate) const fn pi_q23() -> i64`

**See also:** test `pi_q23_is_pi_in_q23`; `cos_q23`, `phase_increment_q32`.

`[@ANCHOR: acos_lut_fixed]` is the `f32` wrapper of the integer `acos`: it quantizes `|x|` to Q23 (clamped to 1.0), restores
the sign, calls `acos_lut_q23` and converts the Q23 radians back to `f32`. `x` must lie in `[-1, 1]` (debug-asserted).
Worst-case error over the whole domain is about 7 Hz of an LSP at 8 kHz sampling, below the 25 Hz quantizer step.

### LSP to LPC conversion (decoder side)

#### `lsp_to_lpc` [@ANCHOR: lsp_to_lpc]

Rebuilds `f32` LPC coefficients from ten LSP angles in radians. `P(z)` is the product of `1 - 2cos(w_i) z^-1 + z^-2` over
the even-indexed LSPs times `(1 + z^-1)`, `Q(z)` the same over the odd-indexed ones times `(1 - z^-1)`; both have degree 11 and
their top terms cancel when summed, so `a = (P + Q) / 2` truncated to eleven terms. Used by the decoders
(`codec2_3200`, `codec2_1600`) and the spectral bridge once the LSPs are decoded.

| Argument | Type | Meaning |
|---|---|---|
| `lsp` | `&[f32; LPC_ORD]` | Ten ascending LSP angles in `(0, pi)`. |

**Returns:** `LpcCoeffs` (`[f32; 11]`), `a[0] = 1`.

**Errors:** none; an out-of-order or out-of-range LSP set is not rejected here (the callers check the order), it just gives
a filter that may be unstable. The decoders pass LSPs already ordered by the quantiser/interpolator (unverified here).

**Special concerns:** pure and allocation-free (fixed-size stack buffers), no locks or I/O; per-frame hot path on the
decode side. `std` feature only.

**Signature:** `pub fn lsp_to_lpc(lsp: &[f32; LPC_ORD]) -> LpcCoeffs`

**See also:** test `lsp_to_lpc_round_trips_lpc_to_lsp_on_real_captured_ak_data`; `build_half_poly`, `poly_mul_fixed`, `lsp_to_lpc_fixed`.

#### `build_half_poly` [@ANCHOR: build_half_poly]

Builds one of `P(z)` or `Q(z)` for `lsp_to_lpc`: it cascades a degree-2 factor `1 - 2*cos(lsp_i)*z^-1 + z^-2` per LSP at
indices `start_offset, start_offset + 2, ...`, then multiplies by the boundary factor `1 + boundary_sign*z^-1`, all in
`f32` and without heap allocation.

| Argument | Type | Meaning |
|---|---|---|
| `cos_lsp` | `&[f32; LPC_ORD]` | `cos` of each LSP. |
| `start_offset` | `usize` | 0 for `P` (even LSPs), 1 for `Q` (odd LSPs). |
| `boundary_sign` | `f32` | `+1.0` for `P`, `-1.0` for `Q`. |

**Returns:** `([f32; HALF_POLY_LEN], usize)`: the ascending-power coefficients in a 12-entry buffer and the used length
(12 for the callers' arguments).

**Errors:** none; `HALF_POLY_LEN = LPC_ORD + 2` is sized for the maximum degree.

**Special concerns:** private, pure, stack buffers only; `std` feature only.

**Signature:** `fn build_half_poly(cos_lsp: &[f32; LPC_ORD], start_offset: usize, boundary_sign: f32) -> ([f32; HALF_POLY_LEN], usize)`

**See also:** test `lsp_to_lpc_round_trips_lpc_to_lsp_on_real_captured_ak_data`; `build_half_poly_q23`.

#### `poly_mul_fixed` [@ANCHOR: poly_mul_fixed]

Plain convolution of two ascending-power polynomials into a fixed-size buffer, returning the product length. "Fixed"
refers to the buffer size (`HALF_POLY_LEN`), not the arithmetic: it is `f32` throughout. A stack buffer is simpler
and cheaper than a `Vec` on the codec's per-frame path.

| Argument | Type | Meaning |
|---|---|---|
| `a` | `&[f32; HALF_POLY_LEN]` | First factor; `a[..a_len]` is used. |
| `a_len` | `usize` | Real length of `a`. |
| `b` | `&[f32]` | Second factor (at most 3 terms in practice). |
| `out` | `&mut [f32; HALF_POLY_LEN]` | Result buffer; `out[..len]` is overwritten. |

**Returns:** `usize`, `a_len + b.len() - 1`.

**Errors:** panics (index out of bounds) if the product length exceeds `HALF_POLY_LEN`, or underflows if `b` is empty; the
callers never do either.

**Special concerns:** private, pure, no allocation, locks or I/O; `std` feature only.

**Signature:** `fn poly_mul_fixed(a: &[f32; HALF_POLY_LEN], a_len: usize, b: &[f32], out: &mut [f32; HALF_POLY_LEN]) -> usize`

**See also:** test `lsp_to_lpc_round_trips_lpc_to_lsp_on_real_captured_ak_data`; `poly_mul_q23`.

The Q23 decoder path (`lsp_to_lpc_fixed`, used by the fixed `Decoder`) mirrors this in integers.

#### `lsp_to_lpc_fixed` [@ANCHOR: lsp_to_lpc_fixed]

The integer `lsp_to_lpc`: it computes `cos` of each Q23 angle with `cos_q23`, builds `P` and `Q` with `build_half_poly_q23`,
and returns `(p + q) >> 1` for eleven Q8.23 coefficients. It is integer end to end (the midpoint is a plain arithmetic
shift, as elsewhere in the port) and is the decoder's no-FPU entry point.

| Argument | Type | Meaning |
|---|---|---|
| `lsp_q23` | `&[i64; LPC_ORD]` | Ten LSP angles in radians, Q23 (`decode_lsps_delta_scalar_fixed` output). |

**Returns:** `[i64; LPC_ORD + 1]`, Q8.23, the same format as the encoder's Levinson output.

**Errors:** none; angles outside `[0, pi]` are clamped by `cos_q23`.

**Special concerns:** pure, no allocation, locks or I/O, safe on any thread; no floating point.

**Signature:** `pub fn lsp_to_lpc_fixed(lsp_q23: &[i64; LPC_ORD]) -> [i64; LPC_ORD + 1]`

**See also:** test `lsp_to_lpc_fixed_matches_lsp_to_lpc_on_real_captured_lsp_data`; `cos_q23`.

#### `cos_q23` [@ANCHOR: cos_q23]

Integer cosine: a Q23 angle in, a Q23 value out. It clamps the angle to `[0, pi]`, divides by pi (one 128-bit integer
division) to get a position in the 4097-entry table, and linearly interpolates between neighbouring entries. Unlike
`acos_lut_fixed` it takes and returns integers, since every caller is already integer.

| Argument | Type | Meaning |
|---|---|---|
| `angle_q23` | `i64` | Angle in radians, Q23. Clamped to `[0, pi_q23()]`; the clamp is silent because the value has passed through several upstream stages. |

**Returns:** `i64`, `cos(angle)` in Q23, with a measured worst-case error under `1e-4` against `f32::cos` over a dense sweep of `[0, pi]` (the test's bound).

**Errors:** none.

**Special concerns:** pure and allocation-free; the table is read-only static data. No locks or I/O.

**Signature:** `pub(crate) fn cos_q23(angle_q23: i64) -> i64`

**See also:** test `cos_q23_matches_plain_float_cos_on_a_dense_sweep_of_its_whole_domain`; `cos_lut_table_q23`, `pi_q23`.

#### `cos_lut_table_q23` [@ANCHOR: cos_lut_table_q23]

The table behind `cos_q23`: `cos(pi * i/4096)` in Q23 for `i` in `0..=4096` (4097 entries). It is a precomputed static
(`tables::LPC_COS_LUT_Q23`), generated in `f32`, so entries are within two units of exact; exactly 1, 0 and -1 at the start,
middle and end.

**Arguments:** none.

**Returns:** `&'static [i32; COS_LUT_SIZE]`.

**Errors:** none.

**Special concerns:** read-only static data, thread-safe, no allocation or locks. Private.

**Signature:** `fn cos_lut_table_q23() -> &'static [i32; COS_LUT_SIZE]`

**See also:** test `cos_lut_table_q23_holds_cos_of_pi_times_i_over_4096`; `cos_q23`.

#### `build_half_poly_q23` [@ANCHOR: build_half_poly_q23]

The Q8.23 twin of `build_half_poly`: the quadratic factor is `[1, -2cos, 1]` in Q23 and the boundary factor `[1, +-1]`. The
`-2 * c` is a Q23 value times a plain integer, so it needs no rescale.

| Argument | Type | Meaning |
|---|---|---|
| `cos_lsp_q23` | `&[i64; LPC_ORD]` | `cos_q23` of each LSP. |
| `start_offset` | `usize` | 0 for `P`, 1 for `Q`. |
| `boundary_sign_q23` | `i64` | `+(1 << 23)` or `-(1 << 23)`. |

**Returns:** `([i64; HALF_POLY_LEN], usize)`, coefficients in Q8.23 and their length.

**Errors:** none.

**Special concerns:** private, pure, stack buffers, no floating point.

**Signature:** `fn build_half_poly_q23(cos_lsp_q23: &[i64; LPC_ORD], start_offset: usize, boundary_sign_q23: i64) -> ([i64; HALF_POLY_LEN], usize)`

**See also:** test `lsp_to_lpc_fixed_matches_lsp_to_lpc_on_real_captured_lsp_data`; `poly_mul_q23`.

#### `poly_mul_q23` [@ANCHOR: poly_mul_q23]

The Q8.23 twin of `poly_mul_fixed`: each product is formed in `i128` (two Q8.23 values can be too wide for `i64`) and shifted
right by 23 before it is accumulated, the same accumulate-then-narrow pattern as `lpc_energy_fixed`.

| Argument | Type | Meaning |
|---|---|---|
| `a`, `a_len` | `&[i64; HALF_POLY_LEN]`, `usize` | First factor and its length. |
| `b` | `&[i64]` | Second factor (Q8.23). |
| `out` | `&mut [i64; HALF_POLY_LEN]` | Result, overwritten up to the product length. |

**Returns:** `usize`, `a_len + b.len() - 1`.

**Errors:** panics on a product longer than `HALF_POLY_LEN` (never from the callers).

**Special concerns:** private, pure, no allocation, no floating point.

**Signature:** `fn poly_mul_q23(a: &[i64; HALF_POLY_LEN], a_len: usize, b: &[i64], out: &mut [i64; HALF_POLY_LEN]) -> usize`

**See also:** test `lsp_to_lpc_fixed_matches_lsp_to_lpc_on_real_captured_lsp_data`; `poly_mul_fixed`.

### Frame energy and bandwidth expansion

#### `lpc_energy_fixed` [@ANCHOR: lpc_energy_fixed]

The `f32` boundary of `lpc_energy_q23`: the prediction-error energy the encoder quantises, the sum `a[i] * R[i]` for
`i = 0..=10`, computed in Q23 and converted to `f32` by dividing by 2^23. Each term is formed in `i128` and shifted right
by 23 before accumulating; the sum stays well inside `i64` for real frames (`|a| <= 77.17`, `|R[j]| <= R[0]`).

| Argument | Type | Meaning |
|---|---|---|
| `a_q23` | `&[i64; LPC_ORD + 1]` | Q8.23 LPC coefficients from the Levinson recursion (before bandwidth expansion). |
| `r_q` | `&[i64; LPC_ORD + 1]` | Q8.23 autocorrelation from `autocorrelate_fixed`. |

**Returns:** `f32`, the energy.

**Errors:** none.

**Special concerns:** pure, no allocation, locks or I/O. It must run before `apply_bw_gamma_fixed`, since the energy is
defined on the un-expanded coefficients. Called by `EncoderFixed` and the 1600 bit/s fixed encoder.

**Signature:** `pub fn lpc_energy_fixed(a_q23: &[i64; LPC_ORD + 1], r_q: &[i64; LPC_ORD + 1]) -> f32`

**See also:** test `lpc_energy_fixed_and_lpc_energy_produce_the_same_real_quantizer_index`; `lpc_energy_q23`.

`[@ANCHOR: apply_bw_gamma_fixed]` multiplies coefficient `a[i]` in place by `0.994^i` (the `BW_GAMMA_Q23` table, Q8.23),
shifting right by 23 (floor). It widens the LPC spectral peaks' bandwidth slightly and must be applied after the energy
is computed, because the energy is defined on the un-expanded coefficients.

