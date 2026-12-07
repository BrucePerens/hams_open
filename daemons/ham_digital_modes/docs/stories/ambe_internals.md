
## AMBE wire layer

### `encode_code_vectors` [@ANCHOR: ambe_mod:encode_code_vectors]

Turns the eight prioritized bit vectors of one TIA-102.BABA AMBE speech frame into the eight channel code vectors that go on the wire.
The first four vectors are Golay(23,12) coded, the next three are Hamming(15,11) coded, the last is left uncoded, and then the
standard's pseudo-random modulation (Eq. 84-94) is XORed in, keyed by the raw first vector `u[0]`. The float encoder
(`ambe/float/tia_102_baba/mod.rs`) and the fixed-point encoder (`ambe/fixed/tia_102_baba/encode.rs`) both call it as the last step of
building a frame. The DVSI chip's own framing lives in the separate `*_chip` variants.

| Argument | Type | Meaning |
|---|---|---|
| `u` | `[u32; 8]` | The prioritized vectors from `prioritize_bits`: `u[0..=3]` fit in 12 bits, `u[4..=6]` in 11 bits, `u[7]` in 7 bits. |

**Returns:** `[u32; 8]`, the modulated code vectors: four 23-bit Golay words, three 15-bit Hamming words and the 7 raw bits.

**Errors:** none. The function trusts the caller for each vector's bit width and does not re-check it, matching `golay_encode` and
`hamming_encode`; an over-wide vector is silently truncated by the `as u16` cast.

**Special concerns:** pure and allocation free. Modulation is keyed from `u[0]`, so a corrupted `u[0]` corrupts the demodulation of
vectors 1 to 6 at the receiver; the receiver-side inverse is `decode_code_vectors`.

**Signature:** `pub fn encode_code_vectors(u: [u32; 8]) -> [u32; 8]`

**See also:** test `encode_code_vectors_produces_exactly_frame_bits_across_all_eight_vectors`; anchors `ambe_mod:decode_code_vectors`.
*(Reference: `src/ambe/float/tia_102_baba/mod.rs`)*

## Codec2 3200 fixed-point FFT arithmetic helpers (fixed_fft)

The integer FFT keeps every butterfly exact while avoiding 128-bit arithmetic whenever the values are small enough, so a few
small helpers choose between equivalent forms; each is tested against the plain exact `i128` expression. All are private to
`src/codec2_3200/fixed_fft.rs` except `mag_sq_raw`, which is `pub(crate)`, and none takes a lock or does I/O.

## Small helpers anchored in slice 3 (wire layout, FEC, tables, tracking, header packing, timing)

### `natural_range` [@ANCHOR: ham_digital_modes:natural_range]

Gives the `(start, length)` of one block of the 144-bit P25 chip wire frame in natural (pre-interleave) order: four 23-bit Golay blocks at
offsets 0, 23, 46 and 69, three 15-bit Hamming blocks at 92, 107 and 122, and the 7 raw bits at 137. Together they tile the frame
exactly once. `block_wire_members` in `wire_format.rs` uses it to locate each block's bits.

| Argument | Type | Meaning |
|---|---|---|
| `block` | `Block` | `Golay { index }` with index 0 to 3, `Hamming { index }` with index 0 to 2, or `Raw`. |

**Returns:** `(usize, usize)`, the start bit and the length.

**Errors:** an index past the last block of its kind is a programming error and panics through `assert!` (usable in `const` context, so it
can fail compilation).

**Special concerns:** pure; the panic is deliberate so a bad index never turns into an out-of-bounds read later.

**Signature:** `const fn natural_range(block: Block) -> (usize, usize)`

**See also:** tests `natural_range_tiles_the_144_bit_frame_exactly_once`, `natural_range_refuses_a_golay_index_past_the_last_block`.
*(Reference: `src/ambe/dvsi_p25fec/wire_format.rs`)*

### `hamming_decode_chip` [@ANCHOR: ham_digital_modes:hamming_decode_chip]

Minimum-distance decoder of the DVSI chip's Hamming(15,11) variant, the inverse of `hamming_encode_chip`. It masks the input to 15 bits
(so bit 15 is ignored), tries all 2048 data words, encodes each with the chip's own parity table and keeps the one closest to the received
word. It recovers every data word exactly and corrects any single flipped bit. It is used by `decode_code_vectors_chip` and by `decode_block` in the chip FEC module.

| Argument | Type | Meaning |
|---|---|---|
| `received` | `u16` | The received 15-bit codeword; bit 15 is masked off. |

**Returns:** `(data, distance)`: the 11-bit data word and the Hamming distance to the chosen codeword, which doubles as the corrected-error
count. Ties keep the lowest data value.

**Errors:** none; an uncorrectable word still returns the nearest codeword with a distance of 2 or more.

**Special concerns:** brute force, 2048 encodes per call, so it is a test and tooling path rather than a hot loop.

**Signature:** `pub fn hamming_decode_chip(received: u16) -> (u16, u32)`

**See also:** test `hamming_decode_chip_recovers_every_data_word_and_corrects_one_flipped_bit`; anchor `ham_digital_modes:dvsi_p25fec_fec_hamming_encode_chip`.
*(Reference: `src/ambe/dvsi_p25fec/fec.rs`)*

### `gain_vector_bits` [@ANCHOR: ham_digital_modes:gain_vector_bits]

The integer-only `bits` half of the TIA-102.BABA gain bit-allocation table: how many bits the quantiser spends on gain element `m` for
a frame with `L` harmonics. It exists so the fixed-point reconstruct and quantize modules can read the bit count without calling any
function that builds an `f64`, even transiently. It indexes the same `GAIN_BIT_ALLOCATION` table as the full float accessor.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Harmonic count, valid 9 to 56. |
| `m` | `u32` | Gain element number, valid 2 to 6. |

**Returns:** `Some(bits)` as `u8`, or `None` when `l` or `m` is outside the valid range.

**Errors:** `None` is the only failure signal; callers (`reconstruct_gain_vector_q16`, the quantiser) propagate it with `?`.

**Special concerns:** pure, no float.

**Signature:** `pub fn gain_vector_bits(l: u32, m: u32) -> Option<u8>`

**See also:** test `gain_vector_bits_agrees_with_the_full_allocation_table_and_refuses_out_of_range`.
*(Reference: `src/ambe/float/tia_102_baba/tables.rs`)*

### `tracking_range` [@ANCHOR: ham_digital_modes:tracking_range]

Returns the contiguous run of pitch candidate indices whose pitch lies within 0.8 to 1.2 of a reference pitch, as the pitch-tracking
window of the fixed-point TIA-102 analysis. The test is exact: pitches are compared as half samples (`p2_of_index`) with the integer
inequality `4*r2 <= 5*c2 <= 6*r2`, so no rounding error moves a candidate in or out. `look_ahead_pitch_tracking` and `look_back_pitch_tracking` both iterate it.

| Argument | Type | Meaning |
|---|---|---|
| `ref_idx` | `usize` | Index of the reference pitch among the `CANDIDATES` (203) candidates. |

**Returns:** `RangeInclusive<usize>` of qualifying indices. It is never empty for a valid index, since the reference itself qualifies.

**Errors:** none.

**Special concerns:** scans all 203 candidates per call; pure.

**Signature:** `fn tracking_range(ref_idx: usize) -> std::ops::RangeInclusive<usize>`

**See also:** test `tracking_range_is_the_exact_eighty_to_one_twenty_percent_window`.
*(Reference: `src/ambe/fixed/tia_102_baba/pitch.rs`)*

### `ratio_q30` [@ANCHOR: ham_digital_modes:ratio_q30]

Divides two wide Q60 energies into a Q30 ratio `error / real` for the fixed-point voicing measure. It shifts both energies right by the
same amount (the number of bits of `real` above 90) so the numerator, shifted left by 30, cannot overflow `i128`, then divides and clamps to
`i64`. If `real` shifts down to zero it returns `ONE_Q30` (1.0). `voicing_measure_q30` calls it with a band's error and real energies.

| Argument | Type | Meaning |
|---|---|---|
| `err` | `i128` | Non-negative error energy, Q60. |
| `real` | `i128` | Non-negative real energy, Q60; must be positive for a meaningful result. |

**Returns:** the ratio as Q30 `i64`.

**Errors:** none returned; a negative `real` would give a meaningless value, and the shift of `bits` assumes non-negative inputs.

**Special concerns:** pure; shifting both operands loses low bits, acceptable for a ratio.

**Signature:** `fn ratio_q30(err: i128, real: i128) -> i64`

**See also:** test `ratio_q30_is_the_q30_quotient_and_survives_very_wide_energies`.
*(Reference: `src/ambe/fixed/tia_102_baba/vuv.rs`)*

### `DStarHeader::pack_field` [@ANCHOR: ham_digital_modes:DStarHeader_pack_field]

Writes one callsign field of a D-STAR header into an output buffer, space-padded on the right to the field's wire width. It is the helper
behind `DStarHeader::pack`, which calls it for the rpt2, rpt1, ur_call, my_call (8 bytes each) and my_call_suffix (4 bytes) fields. It refuses non-ASCII text and an overlong value, and in both cases appends nothing to the buffer.

| Argument | Type | Meaning |
|---|---|---|
| `value` | `&str` | The field text without padding. |
| `width` | `usize` | The fixed wire width in bytes. |
| `out` | `&mut Vec<u8>` | The header body being built; bytes are appended. |

**Returns:** `Ok(())` after appending exactly `width` bytes.

**Errors:** `DStarHeaderError::NonAscii` when `value` has a non-ASCII character; `DStarHeaderError::FieldTooLong` when it is longer than `width`.

**Special concerns:** pure apart from appending to `out`. A header that fails to pack is never sent, so a malformed callsign cannot reach
the transmit path; the check does not validate the callsign's content, only its encoding and length.

**Signature:** `fn pack_field(value: &str, width: usize, out: &mut Vec<u8>) -> Result<(), DStarHeaderError>`

**See also:** test `pack_field_pads_with_spaces_and_refuses_non_ascii_or_overlong_text`; anchor `DStarHeader::pack`.
*(Reference: `src/dstar.rs`)*

### `two_tone_window_len` [@ANCHOR: ham_digital_modes:two_tone_window_len]

Chooses the analysis window length, in samples, for the two-tone timing feature of the RTTY (radio teletype) timing characteriser. The window must span at
least one cycle of the shift frequency (`ceil(sample_rate / shift_hz)`) and be shorter than one symbol at the fastest baud rate
searched (`floor(sample_rate / max_baud)`, exclusive), so that its own geometry artifact cannot land in the baud range and pass as an
answer. It returns the midpoint of that band.

| Argument | Type | Meaning |
|---|---|---|
| `sample_rate` | `u32` | Samples per second. |
| `shift_hz` | `f64` | Mark/space shift, for example 170.0. |
| `max_baud` | `f64` | Highest baud rate the search covers, for example 100.0. |

**Returns:** `Some(len)` (for 48000, 170, 100 the band is 283 to 480 and the result 381), or `None` when no window satisfies both limits.

**Errors:** `None` means this configuration cannot be characterised this way; callers must not force a window anyway.

**Special concerns:** pure; zero `shift_hz` or `max_baud` gives an infinite float and a meaningless usize, so callers pass real values.

**Signature:** `pub fn two_tone_window_len(sample_rate: u32, shift_hz: f64, max_baud: f64) -> Option<usize>`

**See also:** test `two_tone_window_len_is_the_midpoint_of_the_valid_band_or_none`; sibling `two_tone_hop_len`.
*(Reference: `src/timing_characterizer.rs`)*

## Fixed-point AMBE helpers anchored in slice 4 (noise, twiddles, dequantizer, blocks)

### `NoiseState::new` [@ANCHOR: ham_digital_modes:NoiseState_new]

Creates the integer noise generator of the AMBE unvoiced synthesis (Eq. 117, `u(n+1) = (171 u(n) + 11213) mod 53125`) at its
documented start, `u(-105) = 3147`, then runs it 209 steps so the window already holds `u(-104..=104)` for the first frame. The state
is a `last` value and a 209-entry `VecDeque` window. Each synthesiser owns one, so the noise is deterministic from stream start.

**Returns:** a `NoiseState` with a full 209-sample window.

**Errors:** none.

**Special concerns:** allocates the deque once; not shared between threads, one per decoder stream.

**Signature:** `pub fn new() -> Self` (also `Default`)

**See also:** test `noise_state_follows_the_published_recurrence_one_frame_at_a_time`; anchors `NoiseState_step`, `NoiseState_at`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `NoiseState::step` [@ANCHOR: ham_digital_modes:NoiseState_step]

Advances the noise generator by one sample: `last = advance_noise(last)` (the Eq. 117 recurrence, `rem_euclid(53125)`), then pops the oldest
value if the window already holds 209 and pushes the new one. It is private; `new` and `advance_frame` are its only callers.

**Returns:** nothing; mutates `last` and the window.

**Errors:** none.

**Special concerns:** pure integer, constant work per call, one deque push and pop.

**Signature:** `fn step(&mut self)`

**See also:** test `noise_state_follows_the_published_recurrence_one_frame_at_a_time`; anchor `NoiseState_advance_frame`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `NoiseState::advance_frame` [@ANCHOR: ham_digital_modes:NoiseState_advance_frame]

Moves the noise window on by one speech frame, `N` = 160 steps, so the next frame's `n = 0` sits 160 samples later in the sequence. The fixed synthesis state calls it once per frame, which keeps the noise continuous across frame boundaries as the
standard requires.

**Returns:** nothing.

**Errors:** none.

**Special concerns:** 160 deque operations per frame; pure integer.

**Signature:** `pub fn advance_frame(&mut self)`

**See also:** test `noise_state_follows_the_published_recurrence_one_frame_at_a_time`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `NoiseState::at` [@ANCHOR: ham_digital_modes:NoiseState_at]

Reads the noise sample `u(relative)` relative to the current frame's `n = 0`. The window holds `-104..=104`, which covers the 209 samples
the 256-point DFT of the windowed noise and the voiced phase dither need. Anything outside that
range is refused rather than extrapolated.

| Argument | Type | Meaning |
|---|---|---|
| `relative` | `i32` | Offset from the frame's `n = 0`, valid -104 to 104. |

**Returns:** `Some(u)` as `i64` in `0..53125`, or `None` if `relative` is out of range.

**Errors:** `None` outside `-104..=104`. `phase_dither_q16` unwraps it with `expect`, since harmonic numbers 1 to 56 are always inside.

**Special concerns:** read only, `&self`.

**Signature:** `pub fn at(&self, relative: i32) -> Option<i64>`

**See also:** test `noise_state_follows_the_published_recurrence_one_frame_at_a_time`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `ComplexQ16::norm_sqr_q16` [@ANCHOR: ham_digital_modes:ComplexQ16_norm_sqr_q16]

The squared magnitude of an `i64` Q16.16 complex spectral value in Q16.16, computed through an `i128` intermediate so a large bin cannot
overflow: `(re*re + im*im) >> 16`. `unvoiced_spectrum_q16` uses it to get the power of the noise-spectrum bins around each harmonic before rescaling to the decoded amplitude.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `ComplexQ16` | `re`, `im` as `i64` Q16.16. |

**Returns:** the power in Q16.16 as `i64` (truncating shift; the cast narrows).

**Errors:** none; a power above `i64` after the shift would wrap, which real bins do not reach.

**Special concerns:** pure.

**Signature:** `fn norm_sqr_q16(self) -> i64`

**See also:** test `norm_sqr_q16_is_the_squared_magnitude_without_overflow`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `mul_div_wide` [@ANCHOR: ham_digital_modes:mul_div_wide]

Computes `a * b / c` for three Q16.16 `i64` values as one division of a widened `i128` product. `unvoiced_spectrum_q16` uses it to rescale a
spectral bin by `gamma_w * M_l / sqrt(power)` without forming that ratio alone, which would be too coarse for a quiet harmonic, and
without narrowing `b` to `i32` (its `gm_q16` often does not fit). Dividing once also rounds once instead of twice.

| Argument | Type | Meaning |
|---|---|---|
| `a_q16`, `b_q16` | `i64` | The two factors, Q16.16. |
| `c_q16` | `i64` | The divisor, Q16.16. |

**Returns:** `a * b / c` as `i64` (truncating toward zero); the Q16 scales cancel to leave a Q16.16 result.

**Errors:** a zero divisor returns 0 rather than panicking.

**Special concerns:** pure.

**Signature:** `fn mul_div_wide(a_q16: i64, b_q16: i64, c_q16: i64) -> i64`

**See also:** test `mul_div_wide_divides_the_widened_product_once`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `twiddle_q16` [@ANCHOR: ham_digital_modes:twiddle_q16]

Returns `(cos, sin)` of the twiddle angle `2 pi m n / 256` in Q16.16 from a table of the 256 distinct phases, built once in a
`OnceLock` with the same `cos_q16` and `sin_q16` the per-term evaluation used, so results are bit-identical and the 256-point DFTs
evaluate no trigonometry per term. The index is `(m * n) mod 256` taken with `rem_euclid`, so negative products wrap correctly.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `i32` | Frequency bin, for example -128 to 127. |
| `n` | `i32` | Time index. |

**Returns:** `(cos, sin)` as `(i32, i32)` in Q16.16; for `m*n = 0` it is `(65536, 0)`.

**Errors:** none.

**Special concerns:** the first call builds the table; the `OnceLock` makes that thread safe and later calls are lock free reads.

**Signature:** `fn twiddle_q16(m: i32, n: i32) -> (i32, i32)`

**See also:** test `twiddle_q16_is_the_unit_circle_at_256_phases`.
*(Reference: `src/ambe/fixed/general/unvoiced_synthesis.rs`)*

### `phase_dither_q16` [@ANCHOR: ham_digital_modes:phase_dither_q16]

Gives the random phase offset `rho_l(0)` of harmonic `l` (Eq. 141) used when the voiced synthesis starts a harmonic from the unvoiced
state. It maps the noise sample `u_l` in `0..53125` linearly onto the interval from -pi up to just under pi, in Q16.16 radians, as
`u_l * 2pi / 53125 - pi` evaluated as one exact ratio. It is an ordinary bounded angle added in `phi_new_q16`, not an accumulated phase.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | The frame's noise generator. |
| `l` | `u32` | Harmonic number, 1 to 56. |

**Returns:** the angle in Q16.16 radians as `i32`.

**Errors:** panics through `expect` if `l` falls outside the noise window, impossible for 1 to 56.

**Special concerns:** pure, reads the noise state only.

**Signature:** `fn phase_dither_q16(noise: &NoiseState, l: u32) -> i32`

**See also:** test `phase_dither_maps_the_noise_sample_linearly_onto_minus_pi_to_pi`.
*(Reference: `src/ambe/fixed/general/voiced_synthesis.rs`)*

### `dequantize_uniform_q16` [@ANCHOR: ham_digital_modes:dequantize_uniform_q16]

The shared bin-centre formula of Eq. 68 and 71 of the decoder, in Q16.16: `step * (value - 2^(bits-1) + 0.5)`, and 0 for a zero-bit quantiser. It
turns a received quantiser index into the centre of its bin. `reconstruct_gain_vector_q16` and
`reconstruct_higher_order_coefficients_q16` both call it.

| Argument | Type | Meaning |
|---|---|---|
| `quantizer_value` | `u32` | The received index, `0..2^bits`. |
| `bits` | `u8` | Bits allocated to this element; 0 means unquantised. |
| `step_size_q16` | `i32` | Quantiser step, Q16.16. |

**Returns:** the bin centre as Q16.16 `i32`.

**Errors:** none; an index beyond the range just extends the staircase.

**Special concerns:** pure.

**Signature:** `fn dequantize_uniform_q16(quantizer_value: u32, bits: u8, step_size_q16: i32) -> i32`

**See also:** test `dequantize_uniform_returns_the_bin_centre_times_the_step`.
*(Reference: `src/ambe/fixed/tia_102_baba/reconstruct.rs`)*

### `previous_log2_amplitude_q16` [@ANCHOR: ham_digital_modes:previous_log2_amplitude_q16]

Returns `log2` of `M_tilde` for harmonic `j` of the previous frame in Q16.16, the previous frame's harmonic amplitude the gain predictor needs, for any `j >= 0`. It applies the
standard's two boundary assumptions (Eq. 56 and 57): for `j = 0` it returns 0, and for `j` above the previous frame's harmonic count
it clamps to the last harmonic. The amplitude table is one-indexed.

| Argument | Type | Meaning |
|---|---|---|
| `previous_m_q16` | `&[i32]` | Previous amplitudes `M_tilde` of the previous frame, Q16.16, `j = 1..=l_hat_prev` at index `j - 1`. |
| `l_hat_prev` | `u32` | Previous frame's harmonic count; must be at least 1 and at most the slice length. |
| `j` | `u32` | Harmonic index. |

**Returns:** the base-2 logarithm in Q16.16 as `i32`.

**Errors:** an empty table or `l_hat_prev` of 0 with `j > 0` would underflow or index out of range and panic.

**Special concerns:** pure.

**Signature:** `fn previous_log2_amplitude_q16(previous_m_q16: &[i32], l_hat_prev: u32, j: u32) -> i32`

**See also:** test `previous_log2_amplitude_clamps_to_the_last_harmonic_and_is_zero_for_j_zero`.
*(Reference: `src/ambe/fixed/tia_102_baba/prediction.rs`)*

### `partition_into_blocks_q16` [@ANCHOR: ham_digital_modes:partition_into_blocks_q16]

Splits the `L` prediction residuals of a frame into the six blocks of Annex J, whose lengths depend on `L`
(`block_lengths_for_l`). The blocks are consecutive slices of the input, so concatenating them returns the residuals unchanged. The
quantiser then applies a per-block DCT.

| Argument | Type | Meaning |
|---|---|---|
| `residuals_q16` | `&[i32]` | The `L` residuals, Q16.16. |
| `l` | `u32` | Harmonic count, valid 9 to 56. |

**Returns:** `Some([Vec<i32>; 6])`, six owned vectors, or `None`.

**Errors:** `None` when `l` is outside 9 to 56 or `residuals_q16.len() != l`.

**Special concerns:** allocates six vectors per call; pure.

**Signature:** `pub fn partition_into_blocks_q16(residuals_q16: &[i32], l: u32) -> Option<[Vec<i32>; 6]>`

**See also:** test `partition_into_blocks_concatenates_back_to_the_residuals_for_every_l`.
*(Reference: `src/ambe/fixed/tia_102_baba/quantize.rs`)*

## Damaged-frame handling in the float AMBE decoder (slice 5)

### `ErrorPolicy::is_bad` [@ANCHOR: ham_digital_modes_mbe:ErrorPolicy_is_bad]

Decides whether a speech frame counts as damaged, from the corrected-error counts of its two Golay blocks. Under the `Clean` and `Concealing`
policies a frame is bad when the two counts sum to more than 3; under `ChipCompatible` it is bad when the first count is 3 or more and the
second is ignored, reproducing what the real chip does. It is meant to be asked per frame before `bad_frame_action`.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `ErrorPolicy` | `Clean`, `Concealing` (the default) or `ChipCompatible`. |
| `epsilon_c0` | `u32` | Errors corrected in code vector 0. |
| `epsilon_c1` | `u32` | Errors corrected in code vector 1. |

**Returns:** `true` for a damaged frame.

**Errors:** none.

**Special concerns:** pure, `Copy` enum. `ChipCompatible` exists only so conformance tests can compare against the chip; nothing should select it in normal operation.

**Signature:** `pub fn is_bad(self, epsilon_c0: u32, epsilon_c1: u32) -> bool`

**See also:** test `is_bad_follows_each_policys_threshold`.
*(Reference: `src/ambe/float/mbe_synthesis.rs`)*

### `ErrorPolicy::bad_frame_action` [@ANCHOR: ham_digital_modes_mbe:ErrorPolicy_bad_frame_action]

Answers what to do with the n-th damaged frame in a row. For the first three it returns `Repeat` under every policy (use the previous
frame's parameters again); from the fourth on, `Clean` and `Concealing` return `Mute` and `ChipCompatible` returns `Decode`, decoding the
damaged frame as received, which is what the chip does and produces loud bursts, so that policy is a conformance aid only.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `ErrorPolicy` | The policy. |
| `consecutive_bad` | `u32` | 1 for the first damaged frame in a row, 2 for the second, and so on. |

**Returns:** a `BadFrameAction`: `Repeat`, `Mute` or `Decode`.

**Errors:** none; 0 behaves like 1.

**Special concerns:** pure. The caller supplies the running count.

**Signature:** `pub fn bad_frame_action(self, consecutive_bad: u32) -> BadFrameAction`

**See also:** test `bad_frame_action_repeats_three_times_then_mutes_or_decodes`.
*(Reference: `src/ambe/float/mbe_synthesis.rs`)*

### `Descriptor::new` [@ANCHOR: ham_digital_modes_float_conceal:Descriptor_new]

Condenses a decoded frame into what the concealer compares between frames: the fundamental `w0`, the level in dB (RMS of the harmonic amplitudes,
floored at 1e-3), the dB amplitude at sixteen evenly spaced harmonics (each floored at -60 dB) and the voicing of eight evenly
spaced bands. Sampling harmonic `1 + k*L/16` and band `1 + b*L/8` makes frames with different harmonic counts comparable.

| Argument | Type | Meaning |
|---|---|---|
| `w0` | `f64` | Fundamental frequency, radians per sample. |
| `voiced` | `&[bool]` | Voicing per harmonic, one-indexed (index 0 unused). |
| `ml` | `&[f64]` | Harmonic amplitudes, one-indexed; its length is `L + 1`. |

**Returns:** a `Descriptor { w0, level_db, spectrum: [f64; 16], voicing: [bool; 8] }`.

**Errors:** panics if `ml` is empty (the length minus one underflows) or `voiced` is shorter than the indexed band positions; the decoders always pass full-length slices.

**Special concerns:** pure; the descriptors are held by the `Concealer` (previous accepted frame) and discarded afterwards.

**Signature:** `pub fn new(w0: f64, voiced: &[bool], ml: &[f64]) -> Self`

**See also:** test `descriptor_new_reports_level_spectrum_and_band_voicing`; anchor `Concealer_continuity_cost`.
*(Reference: `src/ambe/float/concealment.rs`)*

### `Concealer::continuity_cost` [@ANCHOR: ham_digital_modes_float_conceal:Concealer_continuity_cost]

Computes the cost in nats of accepting a candidate frame given the previous accepted one, so the concealer can choose the most plausible
reading of a damaged frame. The sum has a level term (`|dB difference|` over a scale), a spectral shape term (RMS dB difference over the
16 points over a scale), a cost per voicing band that differs, and, when both frames have any voiced band, a pitch-ratio term
`|ln(w0/w0_prev)|` over a scale. The level, shape and pitch scales are multiplied by `1 + widen_per_repeat * repeats`, so the priors widen
the longer the previous frame has been repeated; the voicing cost does not widen.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&Concealer` | Holds `previous`, `repeats` and the `ConcealParams` scales. |
| `c` | `&Descriptor` | The candidate frame. |

**Returns:** the cost as `f64`, 0 when there is no previous frame.

**Errors:** none.

**Special concerns:** private, called per candidate by `decide`; pure and read only.

**Signature:** `fn continuity_cost(&self, c: &Descriptor) -> f64`

**See also:** test `continuity_cost_adds_level_voicing_and_pitch_terms_and_widens_with_repeats`; anchor `ham_digital_modes:float_concealment_Concealer_decide`.
*(Reference: `src/ambe/float/concealment.rs`)*

## Codec2 3200 fixed-point FFT kernels (fixed_fft, internal stages)

`fft_fixed` and its sparse relatives are built from small kernels, and each is held to the same rule: it must give the integers the textbook
`i128` loop gives. Three transform families share them: the dense stage loop (the `block` family), the sparse-prefix transform for an input whose
only nonzero samples are the first few (the pitch estimator's 64-sample window and the LPC spectrum), and the sparse harmonic inverse
(`SparseInverse`) that skips empty blocks. The generic parameters `FWD` (true: forward, twiddle `(wr, wif)`; false: inverse, `wi = -wif`) and `MODE`
(`MODE_CHECKED`, `MODE_I64`, `MODE_I32`, `MODE_I64_NATIVE`) select the direction and the arithmetic width; `mode_for_sum` (documented with the
earlier fixed_fft entries) picks the mode from the sum of input magnitudes. All of these functions are private (or `pub(crate)`), have no side effects
beyond the buffers passed in, take no locks and never block; none can fail at run time (index errors would be a bug and panic).

## AMBE codec helpers anchored in slice 5 (quantizers, classifiers, interleave, FEC encoders)

Each function here already had an exact-value or float-parity test; the tests cite them. These are the chip-compatible FEC encoders, the D-STAR and AMBE+2
dequantizers and frame classifiers, the pitch quantizers, and the D-STAR wire interleave and frame builder. All are plain synchronous functions: no
I/O, no locks, no global state, no transmitter keying. They sit on the vocoder path only (frames in memory), so no PTT (push to talk), band or transmit-gate logic applies.

## AMBE codec helpers anchored in slice 5 (quantizers, classifiers, interleave, FEC encoders)

### `g3_encode` [@ANCHOR: ham_digital_modes:dvsi_p25fec_fec_g3_encode]

Encodes 8 data bits into the 23-bit `g3` codeword the DVSI chip emits for its third channel block. It is not a standard systematic Golay construction: the codeword is
the XOR of the rows of `G3_GENERATOR` (a rank-8 basis derived from about 3500 captured chip frames) selected by the data bits, most significant bit first. The test
side uses it to build chip-style frames and to check that `g3_decode` round-trips all 256 codewords.

| Argument | Type | Meaning |
|---|---|---|
| `data` | `u8` | The 8 data bits, MSB first (bit 7 selects row 0) |

**Returns:** `u32`, the 23-bit codeword in the low bits; zero data gives zero.
**Errors:** none; every `u8` is valid.
**Special concerns:** pure, constant time. What parameter the 8-bit subspace represents is documented in the source as still open.
**Signature:** `pub fn g3_encode(data: u8) -> u32`
**See also:** tests `g3_encode_of_zero_is_zero`, `g3_decode_round_trips_every_one_of_its_256_real_codewords_with_zero_distance`; `fec_g3_decode`.

### `hamming_encode_chip` [@ANCHOR: ham_digital_modes:dvsi_p25fec_fec_hamming_encode_chip]

Encodes 11 data bits into the chip's real 15-bit systematic Hamming codeword: data in the high 11 bits, 4 parity bits in the low bits. Parity is the XOR of the
`HAMMING_PARITY_CHIP` rows for each set data bit (bit 10 selects row 0). The same abstract [15,11,3] code as the one in `fec.rs`, but with the chip's own column labelling.
`hamming_decode_chip` inverts it by brute-force minimum distance.

| Argument | Type | Meaning |
|---|---|---|
| `data` | `u16` | Data bits; only the low 11 are used (masked with `0x07FF`) |

**Returns:** `u16`, the 15-bit codeword.
**Errors:** none; high bits of `data` are ignored.
**Special concerns:** pure, constant time.
**Signature:** `pub fn hamming_encode_chip(data: u16) -> u16`
**See also:** tests `hamming_encode_chip_of_zero_is_zero`, `hamming_chip_weight_distribution_matches_the_known_enumerator`; `hamming_decode_chip`.

### `dequantize` (fixed AMBE+2) [@ANCHOR: ham_digital_modes:fixed_ambe_plus_2_decode_dequantize]

The fixed-point AMBE+2 dequantizer: turns the raw `b0..b8` indices of one frame into speech parameters, and mirrors the float `dequantize` over representative sequences. It branches on
`classify_b0`: erasure returns `Erasure`; the tone sub-codes return `Tone` carrying the raw parameters; silence returns `Silence` with `L = 14` and resets the decoder state;
otherwise `L` and `w0` come from `L_TABLE` and the Q16/Q32 `W0_TABLE` (a table of f0, multiplied by 2 pi) and `dequantize_speech` applies the differential state.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&RawParameters` | The frame's extracted indices `b0` to `b8` |
| `state` | `&mut MbeDecoderState` | Previous-frame decoder state (`l`, `gamma_q16`, log2 magnitudes); updated in place |

**Returns:** `DequantizedFrame`: `Erasure`, `Tone { raw }`, `Silence { l, w0_q16 }` or `Speech(parameters)`.
**Errors:** none returned. `b0` of 0 to 119 indexes the tables; other values never reach the table lookups.
**Special concerns:** the state advances only on speech and silence; erasures and tones leave it untouched, so the caller decides concealment.
**Signature:** `pub fn dequantize(raw: &RawParameters, state: &mut MbeDecoderState) -> DequantizedFrame`
**See also:** test `fixed_dequantize_matches_float_across_representative_sequences`; `float_ambe_plus_2_decode_classify_b0`.

### `dequantize` (fixed D-STAR) [@ANCHOR: ham_digital_modes:fixed_dstar_decode_dequantize]

The fixed-point D-STAR dequantizer. It extracts the raw indices from the 49-bit parameter word `d`; a tone frame (`b0 & 0x7E == 0x7E`) returns `Tone` from `decode_tone`; otherwise `L` and
`w0` come from the pitch tables by `b0` (clamped to the table length) and `dequantize_speech` reconstructs the speech parameters, updating the state. It gives the same parameters as the float
D-STAR `dequantize` over representative frame sequences.

| Argument | Type | Meaning |
|---|---|---|
| `d` | `u64` | The 49-bit parameter layout (see `extract_raw_parameters`) |
| `state` | `&mut MbeDecoderState` | Previous-frame state, updated on speech frames |

**Returns:** `DequantizedFrame::Speech(parameters)` or `DequantizedFrame::Tone(payload)`.
**Errors:** none; out-of-range `b0` is clamped to the last table entry.
**Special concerns:** pure apart from the state update; no erasure variant (D-STAR damage is handled elsewhere).
**Signature:** `pub fn dequantize(d: u64, state: &mut MbeDecoderState) -> DequantizedFrame`
**See also:** test `fixed_dequantize_matches_float_across_representative_sequences` in `tests/integration/ambe_fixed_dstar.rs`; `float_dstar_decode_classify_b0`.

### `classify_tone_index` (fixed D-STAR) [@ANCHOR: ham_digital_modes:fixed_dstar_decode_classify_tone_index]

Maps the 8-bit tone index of a D-STAR tone frame to its kind using mbelib's range table: 5 to 122 is a single tone, 128 to 163 a dual tone (DTMF is one), anything else invalid. The single tone
frequency is exact in Q16.16, `index * 31.25` Hz (`HZ_PER_INDEX_Q16_16`). It is the fixed twin of the float function and must agree with it for every index.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | Tone index extracted by `decode_tone`, 0 to 255 |

**Returns:** `ToneKind`: `Invalid`, `Single { hz_q16: i32 }` or `Dual`.
**Errors:** none; unknown indices return `Invalid`.
**Special concerns:** pure.
**Signature:** `pub fn classify_tone_index(index: u32) -> ToneKind`
**See also:** test `classify_tone_index_hz_matches_the_float_sibling_exactly`; `float_dstar_decode_classify_tone_index`.

### `quantize_pitch_p8` (fixed AMBE+2) [@ANCHOR: ham_digital_modes:fixed_ambe_plus_2_encode_quantize_pitch_p8]

Returns `b0` for a pitch period of `p8 / 8` samples: the integer port of the float `quantize_pitch`. It converts the period to `omega0 = 2 pi 8 / p8` in Q32 radians per sample
and returns the index of the nearest of the first 120 entries of `W0_TABLE_Q32` (first of equals). The streaming AMBE+2 encoder calls it after pitch refinement.

| Argument | Type | Meaning |
|---|---|---|
| `p8` | `u32` | Pitch period in eighths of a sample; 0 is treated as 1 |

**Returns:** `u32`, `b0` in 0 to 119.
**Errors:** none.
**Special concerns:** a linear scan of 120 entries; pure.
**Signature:** `pub fn quantize_pitch_p8(p8: u32) -> u32`
**See also:** test `pitch_quantizer_matches_the_float_one_for_every_period`; `float_dstar_quantize_quantize_pitch`.

### `quantize_pitch_p8` (fixed D-STAR) [@ANCHOR: ham_digital_modes:fixed_dstar_encode_quantize_pitch_p8]

Returns `b0` for a pitch period of `p8 / 8` samples by inverting the chip's pitch map `f0 = 2^(-4.258618 - 0.021766 b0)`. With `f0 = 8 / p8`,
`b0 = (log2(p8) - 3 - 4.258618) / 0.021766`, evaluated in Q16 with a table-interpolated `log2`, rounded to nearest and clamped to 0 to 125 (126 and 127 are the tone codes).

| Argument | Type | Meaning |
|---|---|---|
| `p8` | `u32` | Pitch period in eighths of a sample; 0 is treated as 1 |

**Returns:** `u32`, `b0` in 0 to 125.
**Errors:** none.
**Special concerns:** pure; integer only.
**Signature:** `pub fn quantize_pitch_p8(p8: u32) -> u32`
**See also:** test `pitch_quantizer_matches_the_float_one_for_every_period`; `float_dstar_quantize_quantize_pitch`.

### `classify_tone_index` (float D-STAR) [@ANCHOR: ham_digital_modes:float_dstar_decode_classify_tone_index]

Classifies a D-STAR tone frame's index per mbelib's range table: 5 to 122 is `Single { hz: index * 31.25 }`, 128 to 163 is `Dual`, and everything else (0 to 4, 123 to 127, 164 and up) is `Invalid`. A live
chip capture of a 200 Hz tone produced index 6, which reads as 187.5 Hz, one quantization step (31.25 Hz) below the stimulus.

| Argument | Type | Meaning |
|---|---|---|
| `index` | `u32` | Tone index from `decode_tone` |

**Returns:** `ToneKind` with an `f64` frequency for single tones.
**Errors:** none.
**Special concerns:** pure; reference for the fixed version.
**Signature:** `pub fn classify_tone_index(index: u32) -> ToneKind`
**See also:** test `classify_tone_index_hz_matches_the_float_sibling_exactly`; `fixed_dstar_decode_classify_tone_index`.

### `classify_b0` (float D-STAR) [@ANCHOR: ham_digital_modes:float_dstar_decode_classify_b0]

Separates tone frames from speech frames by the pitch index `b0`: `b0 & 0x7E == 0x7E` (126 or 127) is `Tone`, everything else `Speech`. D-STAR, matching mbelib exactly, does not treat 120 or 121 as special:
a DTX silence frame at `b0 = 120` decodes as ordinary speech by the reference decoder too. Called by both `dequantize` functions and by the tone round-trip tests.

| Argument | Type | Meaning |
|---|---|---|
| `b0` | `u32` | Pitch/mode index, 0 to 127 |

**Returns:** `FrameKind::Speech` or `FrameKind::Tone`.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn classify_b0(b0: u32) -> FrameKind`
**See also:** tests `classify_b0_matches_mbelib_exactly_not_the_wider_ambe_plus_2_range`, `tone_round_trip_dtmf_and_one_kilohertz`.

### `classify_b0` (float AMBE+2) [@ANCHOR: ham_digital_modes:float_ambe_plus_2_decode_classify_b0]

The AMBE+2 pitch-index classifier: 0 to 119 `Speech`, 120 `DetectedTone`, 121 and 123 `Erasure`, 122 `CallProgress`, 124 and 125 `Silence`, 126 and up `Tone`. Sub-codes 120 and 122 are tone-bearing
(recoverable through the tone-index decoders) rather than true erasures, as confirmed against live chip captures. 126 and 127 (`Tone`) were never observed from the chip and are kept for spec completeness.

| Argument | Type | Meaning |
|---|---|---|
| `b0` | `u32` | Pitch/mode index |

**Returns:** `FrameKind`.
**Errors:** none; every value maps to a kind.
**Special concerns:** pure.
**Signature:** `pub fn classify_b0(b0: u32) -> FrameKind`
**See also:** test `classify_b0_separates_tone_bearing_subcodes_from_genuine_erasure`; `fixed_ambe_plus_2_decode_dequantize`.

### `quantize_pitch` (float D-STAR) [@ANCHOR: ham_digital_modes:float_dstar_quantize_quantize_pitch]

Returns `b0`, the pitch index nearest a target fundamental `w0` (radians per sample): the decoder's `f0`/`w0` formula run in reverse. It converts `f0 = w0 / 2 pi`, estimates `b0` with
`decode::b0_from_f0`, then rounds and clamps to 0 to 125. The fixed `quantize_pitch_p8` must equal it for every pitch period.

| Argument | Type | Meaning |
|---|---|---|
| `w0` | `f64` | Target fundamental in radians per sample; must be finite and positive |

**Returns:** `u32`, `b0` in 0 to 125.
**Errors:** panics (assert) when `w0` is not finite and positive.
**Special concerns:** pure; float.
**Signature:** `pub fn quantize_pitch(w0: f64) -> u32`
**See also:** test `pitch_quantizer_matches_the_float_one_for_every_period`; `fixed_dstar_encode_quantize_pitch_p8`.

### `frame_to_wire_bytes` [@ANCHOR: ham_digital_modes:float_dstar_interleave_frame_to_wire_bytes]

The exact inverse of `wire_bytes_to_frame`: it takes the logical 72-bit D-STAR frame (`C0(24)||C1(23)||C2(11)||C3(14)`, each block MSB-first in the low 72 bits) and scatters each bit through the
`dW`/`dX` interleave tables into 9 chip wire bytes, each byte filled LSB-first. Used when the encoder emits frames to the chip or a D-STAR stream.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `u128` | Logical frame; only the low 72 bits are used |

**Returns:** `[u8; 9]`, the wire bytes in chip order.
**Errors:** none; bits above 72 are masked off.
**Special concerns:** pure.
**Signature:** `pub fn frame_to_wire_bytes(frame: u128) -> [u8; 9]`
**See also:** test `wire_bytes_and_frame_round_trip`; `wire_bytes_to_frame`.

### `wire_bytes_to_frame` [@ANCHOR: ham_digital_modes:float_dstar_interleave_wire_bytes_to_frame]

Converts 9 raw CHAND bytes (chip wire order: bytes as received, each byte's bits LSB-first) into the crate's logical 72-bit frame value `C0(24)||C1(23)||C2(11)||C3(14)`, each block packed
MSB-first, the input convention of `decode::parse_frame`. It places wire bit `i` at row `dW[i]`, column `dX[i]` of a 4 by 24 bit matrix and reads the blocks back out.

| Argument | Type | Meaning |
|---|---|---|
| `bytes` | `&[u8; 9]` | Wire bytes as received |

**Returns:** `u128` holding the 72-bit logical frame.
**Errors:** none.
**Special concerns:** pure; a test checks that `dW`/`dX` partition the 72 bits into the real block sizes.
**Signature:** `pub fn wire_bytes_to_frame(bytes: &[u8; 9]) -> u128`
**See also:** test `wire_bytes_and_frame_round_trip`; `frame_to_wire_bytes`.

### `build_frame` [@ANCHOR: ham_digital_modes:float_dstar_encode_build_frame]

Builds the full transmittable 72-bit logical frame from the 49-bit `d[]` layout: Golay-encodes `C0`'s 12 data bits (the 24th bit is the even parity of the codeword, which decoders here never check),
Golay-encodes and whitens `C1`'s 12 data bits with `C0`'s data as the whitening seed, and carries `C2` (11 bits) and `C3` (14 bits) raw. The result is packed MSB-first and goes to
`frame_to_wire_bytes`.

| Argument | Type | Meaning |
|---|---|---|
| `d` | `u64` | The 49-bit parameter word: `C0` data bits 48..37, `C1` data 36..25, `C2` 24..14, `C3` 13..0 |

**Returns:** `u128`, the logical frame in the low 72 bits.
**Errors:** none; bits of `d` above 49 are ignored by the masks.
**Special concerns:** pure.
**Signature:** `pub fn build_frame(d: u64) -> u128`
**See also:** test `build_frame_round_trips_through_real_wire_bytes`; `c0_field_has_even_parity_like_the_chips_extended_golay_code`.

### `update_xi_max` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_vuv_update_xi_max]

Updates the running maximum of the frame spectral energy `xi_max` (Eq. 41), Q16, used by the voicing threshold. If the new energy `xi_0` exceeds the previous maximum, the result is the midpoint of the two;
otherwise it decays as `(99 xi_max_prev + xi_0) / 100`, never below `XI_MAX_FLOOR_Q16` (20000 in Q16). Called by `determine_voicing` once per frame.

| Argument | Type | Meaning |
|---|---|---|
| `xi_max_prev` | `i128` | Previous maximum, Q16 |
| `xi_0` | `i128` | This frame's `xi_LF + xi_HF`, Q16 |

**Returns:** `i128`, the new `xi_max`, Q16.
**Errors:** none.
**Special concerns:** pure; the stream starts at `XI_MAX_INITIAL_Q16` (the floor).
**Signature:** `pub fn update_xi_max(xi_max_prev: i128, xi_0: i128) -> i128`
**See also:** test `xi_max_update_and_energy_dependent_function_match_the_equations`; `fixed_tia_102_baba_vuv_determine_voicing`.

*(Reference: `src/ambe/dvsi_p25fec/fec.rs`; `src/ambe/fixed/ambe_plus_2/decode.rs`; `src/ambe/fixed/dstar/decode.rs`; `src/ambe/fixed/ambe_plus_2/encode.rs`; `src/ambe/fixed/dstar/encode.rs`; `src/ambe/float/dstar/decode.rs`; `src/ambe/float/ambe_plus_2/decode.rs`; `src/ambe/float/dstar/quantize.rs`; `src/ambe/float/dstar/interleave.rs`; `src/ambe/float/dstar/encode.rs`; `src/ambe/fixed/tia_102_baba/vuv.rs`)*

## Fixed-point TIA-102 analysis chain anchored in slice 6 (pitch tracking and refinement, voicing, amplitudes)

The encoder's analysis side is tested end to end against its float sibling on real speech, and each step is cited by those tests. `PitchAnalysisFrame` builds the pitch error table
E(P) for the 203 candidate periods (21.0 to 122.0 samples in half-sample steps; a silent frame has unit error); `look_back_pitch_tracking`, `look_ahead_pitch_tracking` and
`choose_initial_pitch_estimate` pick the initial estimate; `RefinementFrame`, `window_dft_16384_q22`, `harmonic_amplitude_q16`, `spectrum_error_and_energy`, `refinement_error` and
`refine_pitch` refine it to an eighth of a sample; `xi_over`, `voicing_threshold_q30`, `voicing_measure_q30` and `determine_voicing` make the per-band voiced/unvoiced decisions (Eq. 35 to 41);
`estimate_spectral_amplitudes_q16`, `voiced_amplitude_q16` and `unvoiced_amplitude_q16` produce the harmonic amplitudes; `analyze_at_pitch` ties them together. All are pure integer
functions with no I/O, locks or transmitter involvement.

## Fixed-point TIA-102 analysis chain anchored in slice 6 (pitch tracking and refinement, voicing, amplitudes)

### `PitchAnalysisFrame::new` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_PitchAnalysisFrame_new]

Builds the per-frame analysis state for the pitch error function. It applies the Eq. 9 lowpass (21 taps) to the 301 samples around the center in a Q30 accumulator, block-normalises so the peak lies in
`[2^21, 2^22)`, forms the windowed energy `S`, and the table of integer-lag autocorrelations `R[t]` (about 34 thousand multiply-accumulates, once per frame). An all-zero frame is marked `silent` with zero energy.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[i32]` | PCM samples at 16-bit scale |
| `center` | `usize` | Index of the window center; the function reads `raw[center-160..=center+160]` |

**Returns:** `PitchAnalysisFrame` (`s_energy`, 151 autocorrelation lags, `silent` flag).
**Errors:** panics on an out-of-range index if the slice does not contain the window (caller must supply it).
**Special concerns:** pure; deterministic; the largest cost per frame in the pitch stage.
**Signature:** `pub fn new(raw: &[i32], center: usize) -> Self`
**See also:** test `silent_frame_has_unit_error_and_default_history_index_is_pitch_100`; `error_function`.

### `PitchAnalysisFrame::error_function` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_PitchAnalysisFrame_error_function]

Computes `E(P)` for one candidate index as Q16.16: `(S - P Rsum) / (S (1 - P W4))`, where `Rsum` sums the autocorrelation at lags `0` and every multiple `n P` up to 300 samples (half-sample lags average the
two neighbouring integer lags). An all-zero frame scores the worst error, 1.0 (65536), as the float sibling does; the result is clamped to be at least zero, and a zero denominator also returns 1.0.

| Argument | Type | Meaning |
|---|---|---|
| `idx` | `usize` | Candidate index, 0 to 202 (`P = 21 + idx / 2`) |

**Returns:** `i32`, `E(P)` in Q16.16.
**Errors:** none returned; an index above 202 is not validated here (unknown whether it panics, to-do verify).
**Special concerns:** pure, uses `i128` internally.
**Signature:** `pub fn error_function(&self, idx: usize) -> i32`
**See also:** test `silent_frame_has_unit_error_and_default_history_index_is_pitch_100`; `error_table`.

### `PitchAnalysisFrame::error_table` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_PitchAnalysisFrame_error_table]

Evaluates `error_function` for every one of the 203 candidates and returns them as an `ErrorTable` (`[i32; 203]`, Q16.16). The tracking functions and the initial-estimate choice read the table of the current
and the next two frames. Measured against the float sibling on real speech, the maximum absolute error over all candidates is 0.00002 (as documented in the module header).

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&PitchAnalysisFrame` | The frame state from `new` |

**Returns:** `ErrorTable`.
**Errors:** none.
**Special concerns:** pure; 203 calls to `error_function`.
**Signature:** `pub fn error_table(&self) -> ErrorTable`
**See also:** tests `fixed_pitch_tracking_matches_float_on_real_speech`, `silent_frame_has_unit_error_and_default_history_index_is_pitch_100`.

### `choose_initial_pitch_estimate` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_choose_initial_pitch_estimate]

Section 5.1.4: chooses between the backward estimate and the forward estimate and returns the pitch candidate index. It returns the backward index when its cumulative error `CE_B` is at most 0.48 (Q16.16) or
not greater than the forward `CE_F`, else the forward index.

| Argument | Type | Meaning |
|---|---|---|
| `idx_b`, `ce_b` | `usize`, `i32` | Look-back index and cumulative error, Q16.16 |
| `idx_f`, `ce_f` | `usize`, `i32` | Look-ahead index and cumulative error, Q16.16 |

**Returns:** `usize`, the chosen candidate index.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn choose_initial_pitch_estimate(idx_b: usize, ce_b: i32, idx_f: usize, ce_f: i32) -> usize`
**See also:** tests `fixed_pitch_tracking_matches_float_on_real_speech`, `ambe_fixed_tia_102_baba_pitch_refinement.rs`; `look_back_pitch_tracking`.

### `look_ahead_pitch_tracking` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_look_ahead_pitch_tracking]

Look-ahead tracking (5.1.3) over the error tables of the current and next two frames. It finds the candidate `P0` minimising `E0 + min E1 + min E2` where each next pitch is within 0.8 to 1.2 of the previous
one, then tests sub-multiples of the winner (smallest pitch first, snapped to the half-sample grid) against the three acceptance rules (thresholds 0.85 with ratio 1.7, 0.4 with ratio 3.5, and 0.05), using
multiplied-out ratio tests so no division is needed. The first sub-multiple that passes replaces the winner.

| Argument | Type | Meaning |
|---|---|---|
| `t0`, `t1`, `t2` | `&ErrorTable` | Error tables of the current, next and next-but-one frames |

**Returns:** `(usize, i32)`: the index of `P_hat_F` and its cumulative error `CE_F`, Q16.16.
**Errors:** none.
**Special concerns:** pure; precomputes best values for all 203 candidates (dynamic programming), so it is cheap.
**Signature:** `pub fn look_ahead_pitch_tracking(t0, t1, t2: &ErrorTable) -> (usize, i32)`
**See also:** test `fixed_pitch_tracking_matches_float_on_real_speech`; `choose_initial_pitch_estimate`.

### `look_back_pitch_tracking` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_look_back_pitch_tracking]

Look-back tracking (5.1.2): among candidates within 0.8 to 1.2 of the previous frame's pitch, picks the one with the smallest current error and returns it with the cumulative error
`CE_B = E + prev1 error + prev2 error` (saturated to `i32`). The range is evaluated exactly in half samples. The defaults for the first frames are `(DEFAULT_PITCH_INDEX, 0)`, that is pitch 100.

| Argument | Type | Meaning |
|---|---|---|
| `table` | `&ErrorTable` | This frame's error table |
| `prev1`, `prev2` | `(usize, i32)` | Final (pitch index, error) of the previous two frames |

**Returns:** `(usize, i32)`: index of `P_hat_B` and `CE_B`.
**Errors:** none.
**Special concerns:** pure; the first candidate with the smallest error wins ties.
**Signature:** `pub fn look_back_pitch_tracking(table, prev1, prev2) -> (usize, i32)`
**See also:** test `fixed_pitch_tracking_matches_float_on_real_speech`; `fixed_tia_102_baba_pitch_look_ahead_pitch_tracking`.

### `RefinementFrame::new` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_RefinementFrame_new]

Computes the 256-point windowed DFT `S_w(m)` of one frame, `m = -127..=128`, Q10. It multiplies the 221 samples around the center by the refinement window, then evaluates the DFT directly against a
Q30 cosine table (rounding each bin); negative bins are the conjugates of the positive ones, since the input is real.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[i32]` | PCM samples |
| `center` | `usize` | Window center; reads `raw[center-110..=center+110]` |

**Returns:** `RefinementFrame` holding 256 complex bins.
**Errors:** panics on an out-of-range index if the window is not inside `raw`.
**Special concerns:** pure; about 29 thousand multiply-accumulates per frame.
**Signature:** `pub fn new(raw: &[i32], center: usize) -> Self`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_pitch_refinement.rs`; `sw_at`.

### `RefinementFrame::sw_at` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_RefinementFrame_sw_at]

Reads bin `S_w(m)` (Q10 complex) from the frame's DFT, returning zero outside `-127..=128`. It makes the band loops in the refinement, voicing and amplitude code safe to run past the ends of the table.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `i32` | Bin index |

**Returns:** `Cplx` (`i64` real and imaginary, Q10); zero outside the range.
**Errors:** none.
**Special concerns:** pure, constant time.
**Signature:** `pub fn sw_at(&self, m: i32) -> Cplx`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_pitch_refinement.rs`; `RefinementFrame::new`.

### `window_dft_16384_q22` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_window_dft_16384_q22]

Looks up `W_R(m)`, the refinement window's DFT sampled at 16384 points, Q22, from `WINDOW_DFT_16384_Q22`. The table covers `|m| <= WINDOW_DFT_HALF_RANGE` (512); anything outside is
treated as zero. The reachable range for pitches of at least 19.875 is about 476, so the cutoff is never hit in practice.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `i32` | Window-DFT index (from `Pitch::window_index`) |

**Returns:** `i64`, `W_R(m)` in Q22; 0 outside the table.
**Errors:** none.
**Special concerns:** pure; the float sibling's `window_dft_16384_direct` computes the same function directly.
**Signature:** `pub fn window_dft_16384_q22(m: i32) -> i64`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_pitch_refinement.rs`; `harmonic_amplitude_q16`.

### `harmonic_amplitude_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_harmonic_amplitude_q16]

Estimates the complex amplitude `A_l` of harmonic `l` (Eq. 26 to 28): `sum(S_w(m) W_R(.)) / sum(W_R^2)` over the bins from `ceil(a_l)` up to `ceil(b_l)` (`Pitch::band_start`). The numerator is Q32 and
the denominator Q44, both `i128`; the quotient is Q16 complex. If the denominator is zero (empty band) it returns zero.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The windowed DFT |
| `l` | `u32` | Harmonic number |
| `pitch` | `&Pitch` | Exact-fraction pitch (from `P8` or `omega0`) |

**Returns:** `Cplx`, Q16.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn harmonic_amplitude_q16(frame: &RefinementFrame, l: u32, pitch: &Pitch) -> Cplx`
**See also:** test `fixed_pitch_refinement_matches_float_on_real_speech`; `spectrum_error_and_energy`.

### `spectrum_error_and_energy` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_spectrum_error_and_energy]

Over the bins `m_start <= m < m_end`, returns `(err, real)`: `real = sum |S_w(m)|^2` and `err = sum |S_w(m) - S_synth(m)|^2`, where the synthetic spectrum is built from harmonics `0..=max_l` at the given
pitch (Eq. 25); a bin in no harmonic's band has synthetic value 0. Both are Q60 `i128`. It is the shared core of `refinement_error` (the `err` part) and `voicing_measure_q30` (their ratio).

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `pitch` | `&Pitch` | Candidate pitch |
| `max_l` | `u32` | Highest harmonic included |
| `m_start`, `m_end` | `i32` | Bin range, end exclusive |

**Returns:** `(i128, i128)`: `(err, real)`, Q60.
**Errors:** none.
**Special concerns:** pure; recomputes `harmonic_amplitude_q16` for each harmonic overlapping the range.
**Signature:** `pub fn spectrum_error_and_energy(frame, pitch, max_l, m_start, m_end) -> (i128, i128)`
**See also:** test `fixed_pitch_refinement_matches_float_on_real_speech`; `refinement_error`.

### `refine_pitch` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_refine_pitch]

Refines the half-sample initial pitch candidate to eighth-sample accuracy (the doc comment says quarter-sample, the offsets are eighths): it tries `P = p_hat_i + {-9,-7,-5,-3,-1,1,3,5,7,9}/8`, evaluates
`refinement_error` for each and returns the `P8` with the smallest `E_R` (first of equals, as the float sibling's `min_by`). On real speech it equals the float result on 99.99% of frames.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Windowed DFT of the frame |
| `p_hat_i_index` | `usize` | Initial candidate index from the tracking stage (`P = 21 + index / 2`) |

**Returns:** `u32`, the refined period in eighths of a sample.
**Errors:** none.
**Special concerns:** pure; ten full error evaluations per call, the dominant cost of the refinement stage.
**Signature:** `pub fn refine_pitch(frame: &RefinementFrame, p_hat_i_index: usize) -> u32`
**See also:** test `fixed_pitch_refinement_matches_float_on_real_speech`; `refinement_error`.

### `refinement_error` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_pitch_refinement_refinement_error]

The refinement error `E_R` (Eq. 24) at a given pitch, Q60. It takes `L_est` from the pitch (`floor(0.9254 P / 2 - 1/2)`), the upper bin, and sums the spectral error over bins 50 up to that bin for
harmonics up to `L_est + 1`, via `spectrum_error_and_energy`. `refine_pitch` minimises it.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `pitch` | `&Pitch` | Pitch under test |

**Returns:** `i128`, `E_R`, Q60.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn refinement_error(frame: &RefinementFrame, pitch: &Pitch) -> i128`
**See also:** test `fixed_pitch_refinement_matches_float_on_real_speech`; `refine_pitch`.

### `determine_voicing` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_vuv_determine_voicing]

Decides voiced or unvoiced for each frequency band and updates `xi_max`. It computes `L_hat` and `K_hat` from the pitch, the low- and high-frequency energies (`xi_lf`, `xi_hf`), updates `xi_max`
(`update_xi_max`), the energy-dependent function `M(xi)`, then for each band `k` declares it voiced when the measure `D_k` is below the threshold `Theta_xi(k)`. The previous frame's decision for the
same band feeds the threshold; missing entries count as unvoiced.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `pitch` | `&Pitch` | Refined pitch |
| `initial_pitch_error_q16` | `i32` | `E(P_hat_I)`, Q16.16 |
| `xi_max_prev_q16` | `i128` | Running maximum from the previous frame |
| `previous_v` | `&[bool]` | Previous frame's band decisions; empty for the first frame |

**Returns:** `(Vec<bool>, i128)`: one flag per band (`K_hat` entries) and the new `xi_max`, Q16.
**Errors:** none.
**Special concerns:** pure; allocates the result vector.
**Signature:** `pub fn determine_voicing(frame, pitch, initial_pitch_error_q16, xi_max_prev_q16, previous_v) -> (Vec<bool>, i128)`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `voicing_measure_q30`, `voicing_threshold_q30`.

### `voicing_measure_q30` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_vuv_voicing_measure_q30]

The band voicing measure `D_k` (Eq. 35 and 36) in Q30: the ratio of the synthetic-spectrum error to the real energy over the band's bins, from `spectrum_error_and_energy` and a wide-range `ratio_q30`. Band `k` covers
harmonics `3k-2` to `3k` (the highest band extends to `L_hat`). A band with no spectral energy counts as maximally unvoiced (1.0), as in the float sibling.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `k` | `u32` | Band number, from 1 |
| `l_hat` | `u32` | Harmonic count |
| `pitch` | `&Pitch` | Pitch |
| `is_highest_band` | `bool` | The band extends to `L_hat` instead of `3k` |

**Returns:** `i64`, `D_k` in Q30; `ONE_Q30` when the band has no energy.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn voicing_measure_q30(frame, k, l_hat, pitch, is_highest_band) -> i64`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `determine_voicing`.

### `voicing_threshold_q30` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_vuv_voicing_threshold_q30]

The voicing threshold `Theta_xi(k)` (Eq. 37) in Q30. If the initial pitch error exceeds 0.5 and `k >= 2` the threshold is zero (the band is forced unvoiced). Otherwise it is `M(xi) * (1 - 0.3096 (k-1) omega0)`,
scaled by 9/16 when the previous frame's band was voiced and by 9/20 when it was not.

| Argument | Type | Meaning |
|---|---|---|
| `k` | `u32` | Band number from 1 |
| `omega0_q30` | `i64` | Fundamental in radians per sample, Q30 |
| `initial_pitch_error_q16` | `i32` | `E(P_hat_I)`, Q16.16 |
| `previous_band_voiced` | `bool` | Previous frame's decision for this band |
| `m_xi_q30` | `i64` | Energy-dependent function `M(xi)`, Q30 |

**Returns:** `i64`, the threshold in Q30.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn voicing_threshold_q30(k, omega0_q30, initial_pitch_error_q16, previous_band_voiced, m_xi_q30) -> i64`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `determine_voicing`.

### `xi_over` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_vuv_xi_over]

Private helper giving the normalised spectral energy `sum |S_w(m)|^2 / W_R(0)^2` over bins `lo..=hi`, Q16. `xi_lf` uses bins 0 to 63 (Eq. 38) and `xi_hf` bins 64 to 128 (Eq. 39); their sum is `xi_0` used by
`determine_voicing`. The sum is in Q20 and shifted by 40 before dividing by the squared window DC gain in Q44.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `lo`, `hi` | `i32` | Inclusive bin range |

**Returns:** `i128`, Q16.
**Errors:** none (a zero window DC gain would divide by zero; the table value is nonzero).
**Special concerns:** pure; private.
**Signature:** `fn xi_over(frame: &RefinementFrame, lo: i32, hi: i32) -> i128`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `update_xi_max`.

### `estimate_spectral_amplitudes_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_spectral_amplitude_estimate_spectral_amplitudes_q16]

Returns `M_hat_l` for `l = 1..=l_hat` in Q16, using the voiced estimator (`voiced_amplitude_q16`) for harmonics whose band was decided voiced and the unvoiced estimator (`unvoiced_amplitude_q16`) otherwise.
The band of harmonic `l` is `ceil(l / 3)` limited to `K_hat`; a band index missing from `voiced` counts as unvoiced.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `l_hat` | `u32` | Harmonic count |
| `k_hat` | `u32` | Band count |
| `pitch` | `&Pitch` | Pitch |
| `voiced` | `&[bool]` | Band decisions from `determine_voicing` |

**Returns:** `Vec<i64>` of `l_hat` amplitudes, Q16 (about `3.3e4 * 2^16` for a full-scale sine, hence `i64`).
**Errors:** none.
**Special concerns:** pure; allocates.
**Signature:** `pub fn estimate_spectral_amplitudes_q16(frame, l_hat, k_hat, pitch, voiced) -> Vec<i64>`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `analyze_at_pitch`.

### `voiced_amplitude_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_spectral_amplitude_voiced_amplitude_q16]

The voiced amplitude `A_voiced(l)` (Eq. 43), Q16: `sqrt(E_sig / E_win)` over the harmonic's band, where `E_sig = sum |S_w(m)|^2` (Q20) and `E_win = sum W_R^2` (Q44). The root is an integer square root
of `E_sig * 2^56 / E_win`, so no precision is lost before it.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `l` | `u32` | Harmonic |
| `pitch` | `&Pitch` | Pitch |

**Returns:** `i64`, Q16; 0 when the window energy is zero.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn voiced_amplitude_q16(frame: &RefinementFrame, l: u32, pitch: &Pitch) -> i64`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `unvoiced_amplitude_q16`.

### `unvoiced_amplitude_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_spectral_amplitude_unvoiced_amplitude_q16]

The unvoiced amplitude `A_unvoiced(l)` (Eq. 44), Q16: `sqrt(E_sig / width) / sum(w_R)`, where `width` is the number of bins in the band and `sum(w_R)` equals the window DC gain `W_R(0)` (Q22).
Implemented as `isqrt(E_sig_q20 * 2^12 / width) * 2^22 / W_R(0)`.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Measured spectrum |
| `l` | `u32` | Harmonic |
| `pitch` | `&Pitch` | Pitch |

**Returns:** `i64`, Q16; 0 for an empty band.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn unvoiced_amplitude_q16(frame: &RefinementFrame, l: u32, pitch: &Pitch) -> i64`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `voiced_amplitude_q16`.

### `analyze_at_pitch` (fixed) [@ANCHOR: ham_digital_modes:fixed_mbe_encode_analyze_at_pitch]

Per-harmonic voicing (`voiced[h]`, index 0 unused) and amplitudes (`ml[h]`, Q16, index 0 unused) for harmonics `1..=l` at a pitch, mirroring the float `analyze_at_pitch` exactly. It calls `determine_voicing`,
stores the new `xi_max` and band decisions in the state, pads the bands to `K_hat(l)` with the last decision, then lets each harmonic take its band's flag and amplitude from
`estimate_spectral_amplitudes_q16`.

| Argument | Type | Meaning |
|---|---|---|
| `refinement` | `&RefinementFrame` | Measured spectrum |
| `initial_pitch_error_q16` | `i32` | `E(P_hat_I)`, Q16.16 |
| `pitch` | `&Pitch` | Pitch to analyse at (the refined pitch or a decoder-quantized one) |
| `l` | `u32` | Harmonic count |
| `state` | `&mut AnalysisState` | `xi_max_q16` and previous band decisions; updated |

**Returns:** `(Vec<bool>, Vec<i64>)`, each of length `l + 1`.
**Errors:** none.
**Special concerns:** mutates `state`, so frames must be analysed in order, once each.
**Signature:** `pub fn analyze_at_pitch(refinement, initial_pitch_error_q16, pitch, l, state) -> (Vec<bool>, Vec<i64>)`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `fixed_mbe_encode_analyze_and_quantize`.

*(Reference: `src/ambe/fixed/tia_102_baba/pitch.rs`; `src/ambe/fixed/tia_102_baba/pitch_refinement.rs`; `src/ambe/fixed/tia_102_baba/vuv.rs`; `src/ambe/fixed/tia_102_baba/spectral_amplitude.rs`; `src/ambe/fixed/mbe_encode.rs`)*

## Fixed and float AMBE codec chain anchored in slice 7 (encoders, decoders, synthesis, concealment)

The streaming encoders take PCM and return frames: `push_samples`, then `next_frame` until it returns `None`, then `finish`. They are in-memory
state machines (no I/O, no locks, no threads; a single owner calls them in order), so no transmitter keying, PTT, band check or transmit gate applies here; whatever carries the
frames to a radio or chip does that. Each fixed encoder has a float sibling with the same surface, and the parity tests run both on real speech.

## Fixed and float AMBE codec chain anchored in slice 7 (encoders, decoders, synthesis, concealment)

### `Encoder::new` (fixed D-STAR) [@ANCHOR: ham_digital_modes:fixed_dstar_encoder_Encoder_new]

Creates the streaming fixed-point D-STAR encoder: a `FrameAnalyzer` whose analysis-center offset is set to `CHIP_ALIGNED_CENTER_OFFSET` (-80 samples, the offset at which its pitch track lines up with the chip's),
a default `HighPassFilter`, a mirror of the fixed decoder state (`MbeDecoderState::initial()`) and a fresh `AnalysisState`. The mirror is advanced by dequantizing each emitted frame so the quantizer sees the same
predictor state as a receiving decoder.

| Argument | Type | Meaning |
|---|---|---|
| none | | |

**Returns:** `Encoder`.
**Errors:** none.
**Special concerns:** `set_center_offset` can change the alignment afterwards; `Default` calls `new`.
**Signature:** `pub fn new() -> Self`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `float_dstar_encoder_Encoder_new`.

### `Encoder::next_frame` (fixed D-STAR) [@ANCHOR: ham_digital_modes:fixed_dstar_encoder_Encoder_next_frame]

Returns the next 72-bit logical D-STAR frame once enough look-ahead has been pushed (two frames), else `None`. It takes the frame's analysis from `FrameAnalyzer::next_analysis`; if `detect_tone` finds a tone in the frame's
160 samples it returns a tone frame (DTMF index `128 + row + 4*col`, or the single-tone index); otherwise it quantizes the pitch with `quantize_pitch_p8`, takes `L` from `L_TABLE`, runs `analyze_and_quantize` against the mirror
state, packs `b0..b8` with `pack_raw_parameters`, advances the mirror with `dequantize`, and builds the frame with `build_frame`.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Advances the analyzer, the mirror decoder state and the voicing history |

**Returns:** `Option<u128>`: the logical frame in the low 72 bits (use `frame_to_wire_bytes` for chip wire bytes), or `None` when more input is needed.
**Errors:** none returned.
**Special concerns:** stateful: frames must be pulled in order, and calling it also advances the mirror, so it is not idempotent.
**Signature:** `pub fn next_frame(&mut self) -> Option<u128>`
**See also:** test in `tests/integration/ambe_fixed_dstar_encoder.rs` (`speech_parity_with_the_float_encoder_first_150_frames`); `fixed_dstar_encoder_Encoder_finish`.

### `Encoder::finish` (fixed D-STAR) [@ANCHOR: ham_digital_modes:fixed_dstar_encoder_Encoder_finish]

Flushes the encoder at the end of the input: it calls `FrameAnalyzer::finish_input` (which pads with silence so every pushed sample's frame is complete), then drains `next_frame` into a vector. Call it once after the last
`push_samples`; the returned frames are the ones still held back by the two-frame look-ahead.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Consumed in effect: no more input should be pushed afterwards |

**Returns:** `Vec<u128>`, the remaining logical frames (possibly empty).
**Errors:** none.
**Special concerns:** the silence padding makes the last frames cover silence, so the output count equals the input length rounded up to whole frames of 160 samples (as parity tests check against the float encoder).
**Signature:** `pub fn finish(&mut self) -> Vec<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `fixed_dstar_encoder_Encoder_next_frame`.

### `Encoder::next_frame` (fixed AMBE+2) [@ANCHOR: ham_digital_modes:fixed_ambe_plus_2_encoder_Encoder_next_frame]

The AMBE+2 half-rate streaming step, same structure as the D-STAR encoder: analysis, tone detection (a tone frame via `build_tone_frame` with the DTMF or single tone index and the amplitude field from `amplitude_field_q16`),
else `quantize_pitch_p8` for `b0`, `analyze_and_quantize` against the mirror, `dequantize(&raw, mirror)` to advance the mirror state, and `build_frame(&raw)`. Returns `None` until the look-ahead is filled.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Advances the analyzer, mirror state and analysis history |

**Returns:** `Option<u128>`, the 72-bit logical frame.
**Errors:** none.
**Special concerns:** stateful, in order; no interleaving into wire bytes (see the AMBE+2 interleave helpers).
**Signature:** `pub fn next_frame(&mut self) -> Option<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames` in `tests/integration/ambe_fixed_ambe_plus_2_encoder.rs`; `float_ambe_plus_2_encoder_Encoder_next_frame`.

### `Encoder::finish` (fixed AMBE+2) [@ANCHOR: ham_digital_modes:fixed_ambe_plus_2_encoder_Encoder_finish]

Ends an AMBE+2 stream: pads the analyzer with silence through `finish_input` and drains `next_frame`, returning the frames that were waiting on look-ahead. Call once after the last samples.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Further `push_samples` afterwards would start from padded silence |

**Returns:** `Vec<u128>` of 72-bit logical frames.
**Errors:** none.
**Special concerns:** idempotent padding (`finish_input` pads once), so a second call returns an empty vector.
**Signature:** `pub fn finish(&mut self) -> Vec<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `fixed_ambe_plus_2_encoder_Encoder_next_frame`.

### `Encoder::next_frame` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encoder_Encoder_next_frame]

Encodes the next TIA-102.BABA frame as eight code vectors once enough look-ahead has been pushed, else `None`. It takes the frame analysis from `FrameAnalyzer::next_analysis` and calls
`encode_frame` with the refined pitch, the initial pitch error and the previous `FrameState`. On success the state advances and the frame is remembered; if analysis fails (degenerate pitch or `L_hat`)
the failure counter `failed_frames` is incremented and the previous frame is repeated (or all zeros before any frame).

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Advances analyzer and frame state |

**Returns:** `Option<[u32; 8]>`, the eight code vectors, or `None` when more input is needed.
**Errors:** none returned; failures are counted in the public field `failed_frames`.
**Special concerns:** two frames of look-ahead delay; stateful.
**Signature:** `pub fn next_frame(&mut self) -> Option<[u32; 8]>`
**See also:** test `tia_parity_first_150_frames`; `float_tia_102_baba_encoder_Encoder_next_frame`.

### `Encoder::finish` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encoder_Encoder_finish]

Pads the analyzer with silence so every pushed sample's frame can be emitted, then drains `next_frame` and returns the remaining frames. Call once at the end of the input.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Stream is finished afterwards |

**Returns:** `Vec<[u32; 8]>`, the remaining code-vector frames.
**Errors:** none.
**Special concerns:** failed frames inside the flush also count in `failed_frames`.
**Signature:** `pub fn finish(&mut self) -> Vec<[u32; 8]>`
**See also:** test `tia_parity_first_150_frames`; `fixed_tia_102_baba_encoder_Encoder_next_frame`.

### `FrameAnalyzer::finish_input` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encoder_FrameAnalyzer_finish_input]

Marks the end of the input and pads the analyzer's sample buffer with `3 * 160 + 2 * 160` zeros (silence), once, so the last real frames have the look-ahead and margin they need. After it,
`next_analysis` stops when the next frame's center is beyond the real samples. A second call does nothing.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut FrameAnalyzer` | Sets the `finished` flag |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** do not push samples afterwards.
**Signature:** `pub fn finish_input(&mut self)`
**See also:** test `streaming_fixed_analyzer_matches_the_float_analyzer_on_real_speech`; `next_analysis`.

### `FrameAnalyzer::next_analysis` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encoder_FrameAnalyzer_next_analysis]

Produces the analysis of the next frame, or `None` if more input is needed (or the stream is exhausted after `finish_input`). It builds (and caches) the pitch error tables for frames `k`, `k+1`, `k+2`, runs the look-back and
look-ahead tracking with the previous two frames' results, chooses the initial pitch, refines it to eighth samples, and returns a `FrameAnalysis` with `p8`, the exact `Pitch`, `initial_pitch_error_q16`, the `RefinementFrame` and the
frame's own 160 `slot_samples` (used by tone detection). It also drops tables and input samples no longer needed.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut FrameAnalyzer` | Holds the sample buffer, error tables and pitch history |

**Returns:** `Option<FrameAnalysis>`.
**Errors:** none; `None` means wait for more samples.
**Special concerns:** stateful and in-order; trims the buffer, so earlier frames cannot be re-analysed.
**Signature:** `pub fn next_analysis(&mut self) -> Option<FrameAnalysis>`
**See also:** test `streaming_fixed_analyzer_matches_the_float_analyzer_on_real_speech`; `fixed_tia_102_baba_pitch_look_ahead_pitch_tracking`.

### `FrameAnalyzer::table` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encoder_FrameAnalyzer_table]

Private helper that ensures the pitch error table for frame `k` is in the analyzer's cache. If it is absent it computes the frame's center (`LEAD + k*160 + center_offset`, never below `MARGIN`), builds a
`PitchAnalysisFrame` from the buffered samples and stores its `error_table()`. Frames are tabled once and reused by the three frames that look at them.

| Argument | Type | Meaning |
|---|---|---|
| `k` | `usize` | Frame number |

**Returns:** nothing.
**Errors:** may panic if the buffer does not yet cover the window; `next_analysis` checks `available` first.
**Special concerns:** private; mutates the cache.
**Signature:** `fn table(&mut self, k: usize)`
**See also:** test `streaming_fixed_analyzer_matches_the_float_analyzer_on_real_speech`; `PitchAnalysisFrame::error_table`.

### `HighPassFilter::step` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encoder_HighPassFilter_step]

One sample of the standard's input high-pass filter (Eq. 3), `H(z) = (1 - z^-1) / (1 - 0.99 z^-1)`, in integers: the recursive state is kept in Q16 and the pole `0.99` in Q30, so the result is the exact response rounded to an
integer sample with no accumulating rounding error. It removes DC offset, which would otherwise corrupt the pitch error function. Every streaming encoder calls it on each pushed sample.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut HighPassFilter` | Holds the previous input and previous output (Q16) |
| `x` | `i32` | Input PCM sample |

**Returns:** `i32`, the filtered sample (may exceed 16 bits; callers saturate where they need `i16`).
**Errors:** none.
**Special concerns:** stateful; one filter per stream.
**Signature:** `pub fn step(&mut self, x: i32) -> i32`
**See also:** test `tia_parity_first_150_frames`; `float_tia_102_baba_encoder_HighPassFilter_step`.

### `Encoder::new` (float D-STAR) [@ANCHOR: ham_digital_modes:float_dstar_encoder_Encoder_new]

Creates the float D-STAR streaming encoder: analyzer with center offset `CHIP_ALIGNED_CENTER_OFFSET` (-80, where voiced frames agree with the chip's pitch index within 2 steps 66% of the time),
the high-pass filter, a `DStarDecoderState::initial()` mirror and a fresh `AnalysisState`. It deliberately does not copy the chip's habit of parking all-unvoiced frames on `b0 = 34` (documented in a comment, since it lowers envelope correlation).

| Argument | Type | Meaning |
|---|---|---|
| none | | |

**Returns:** `Encoder`.
**Errors:** none (`push_samples` panics on non-finite samples).
**Special concerns:** input is `&[f64]` whole-number PCM.
**Signature:** `pub fn new() -> Self`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `fixed_dstar_encoder_Encoder_new`.

### `Encoder::next_frame` (float D-STAR) [@ANCHOR: ham_digital_modes:float_dstar_encoder_Encoder_next_frame]

The float D-STAR streaming step and the reference for the fixed one: a tone frame if `detect_tone` fires on the slot samples, else `b0 = quantize_pitch(omega0_hat)`, `L` from `L_TABLE`, `analyze_at_pitch` for voicing and amplitudes,
`quantize_speech` against the mirror state with the D-STAR mode tables, `pack_raw_parameters`, `dequantize` to advance the mirror, and `build_frame`. Returns `None` until look-ahead is available.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Advances analyzer, mirror and analysis state |

**Returns:** `Option<u128>`, the 72-bit logical frame.
**Errors:** none.
**Special concerns:** stateful, in order.
**Signature:** `pub fn next_frame(&mut self) -> Option<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `fixed_dstar_encoder_Encoder_next_frame`.

### `Encoder::finish` (float D-STAR) [@ANCHOR: ham_digital_modes:float_dstar_encoder_Encoder_finish]

Float D-STAR flush: `finish_input` pads the analyzer with silence, then `next_frame` is drained into a vector. Same contract as the fixed `finish`.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Ends the stream |

**Returns:** `Vec<u128>`.
**Errors:** none.
**Special concerns:** call once after the last `push_samples`.
**Signature:** `pub fn finish(&mut self) -> Vec<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `fixed_dstar_encoder_Encoder_finish`.

### `Encoder::next_frame` (float AMBE+2) [@ANCHOR: ham_digital_modes:float_ambe_plus_2_encoder_Encoder_next_frame]

Float AMBE+2 step: tone frame via `build_tone_frame` (tone index from `dtmf_tone_idx` or the single-tone index, amplitude field from `amplitude_field`), else `quantize_pitch(omega0_hat)`, `L_TABLE`, `W0_TABLE` for `f0`,
`analyze_at_pitch`, `quantize_speech` with the AMBE+2 mode tables (`hoc_b8_even_only` false, `rho` 0.65), `dequantize` for the mirror and `build_frame`.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Advances analyzer and state |

**Returns:** `Option<u128>`.
**Errors:** none.
**Special concerns:** stateful, in order.
**Signature:** `pub fn next_frame(&mut self) -> Option<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames` in `tests/integration/ambe_fixed_ambe_plus_2_encoder.rs`; `fixed_ambe_plus_2_encoder_Encoder_next_frame`.

### `Encoder::finish` (float AMBE+2) [@ANCHOR: ham_digital_modes:float_ambe_plus_2_encoder_Encoder_finish]

Float AMBE+2 flush: pad the analyzer with silence and drain `next_frame`, returning the frames still held by the look-ahead.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Ends the stream |

**Returns:** `Vec<u128>`.
**Errors:** none.
**Special concerns:** call once.
**Signature:** `pub fn finish(&mut self) -> Vec<u128>`
**See also:** test `speech_parity_with_the_float_encoder_first_150_frames`; `fixed_ambe_plus_2_encoder_Encoder_finish`.

### `Encoder::next_frame` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_encoder_Encoder_next_frame]

The float TIA-102.BABA encoder step. It records `last_analysis` (initial pitch, refined `omega0_hat`, initial pitch error) for diagnostics and calls `encode_frame`, or `encode_frame_chip_wire` when the encoder was configured
to emit the DVSI chip's framing, with the analysis and previous state. A failed frame increments `failed_frames` and repeats the previous frame (zeros before the first).

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Advances analyzer and frame state |

**Returns:** `Option<[u32; 8]>`, `None` while waiting for look-ahead.
**Errors:** none returned.
**Special concerns:** stateful; chip framing is a configuration choice of the encoder.
**Signature:** `pub fn next_frame(&mut self) -> Option<[u32; 8]>`
**See also:** test `tia_parity_first_150_frames`; `fixed_tia_102_baba_encoder_Encoder_next_frame`.

### `Encoder::finish` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_encoder_Encoder_finish]

Pads the float analyzer with silence and drains `next_frame`, returning the remaining code-vector frames.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut Encoder` | Ends the stream |

**Returns:** `Vec<[u32; 8]>`.
**Errors:** none.
**Special concerns:** call once.
**Signature:** `pub fn finish(&mut self) -> Vec<[u32; 8]>`
**See also:** test `tia_parity_first_150_frames`; `fixed_tia_102_baba_encoder_Encoder_finish`.

### `FrameAnalyzer::finish_input` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_encoder_FrameAnalyzer_finish_input]

Pads the float analyzer's buffer with `3 * 160 + 2 * 160` zero samples once, so every pushed sample's frame can be analysed; call once, then drain `next_analysis`. A second call does nothing.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut FrameAnalyzer` | Sets `finished` |

**Returns:** nothing.
**Errors:** none.
**Special concerns:** no pushes afterwards.
**Signature:** `pub fn finish_input(&mut self)`
**See also:** test `streaming_fixed_analyzer_matches_the_float_analyzer_on_real_speech`; `fixed_tia_102_baba_encoder_FrameAnalyzer_finish_input`.

### `FrameAnalyzer::next_analysis` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_encoder_FrameAnalyzer_next_analysis]

Returns the next frame's analysis if enough look-ahead has been pushed (and, after `finish_input`, while frames still cover real input), else `None`. It follows the same procedure as the fixed analyzer in f64: error tables for
three frames, look-back and look-ahead tracking, initial estimate, refinement, and the frame's slot samples for tone detection.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut FrameAnalyzer` | Buffer, tables, pitch history |

**Returns:** `Option<FrameAnalysis>` (float fields such as `initial_pitch`, `omega0_hat`, `initial_pitch_error`).
**Errors:** none.
**Special concerns:** stateful, in order.
**Signature:** `pub fn next_analysis(&mut self) -> Option<FrameAnalysis>`
**See also:** test `streaming_fixed_analyzer_matches_the_float_analyzer_on_real_speech`; `fixed_tia_102_baba_encoder_FrameAnalyzer_next_analysis`.

### `FrameAnalyzer::table` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_encoder_FrameAnalyzer_table]

Private: ensures the pitch error table for frame `k` is cached, computing it with `ErrorTable::compute` on the buffered samples at that frame's center if it is not. Tables are shared by the three frames that need them.

| Argument | Type | Meaning |
|---|---|---|
| `k` | `usize` | Frame number |

**Returns:** nothing.
**Errors:** none expected; `next_analysis` checks availability first.
**Special concerns:** private; mutates the cache.
**Signature:** `fn table(&mut self, k: usize)`
**See also:** test `streaming_fixed_analyzer_matches_the_float_analyzer_on_real_speech`; `fixed_tia_102_baba_encoder_FrameAnalyzer_table`.

### `HighPassFilter::step` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_encoder_HighPassFilter_step]

One sample of the input high-pass filter. `x` is a whole-number PCM value (rounded to `i64`); the arithmetic is the same Q16/Q30 integer recursion as the fixed filter, so the float and fixed encoders see
bit-identical filtered input, and the result is the rounded whole-number output as `f64`. Without the filter a DC offset makes quiet frames look periodic at every lag.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut HighPassFilter` | Filter state |
| `x` | `f64` | Whole-number PCM sample |

**Returns:** `f64`, the filtered sample.
**Errors:** none (NaN input is rejected earlier in `push_samples`).
**Special concerns:** stateful.
**Signature:** `pub fn step(&mut self, x: f64) -> f64`
**See also:** test `tia_parity_first_150_frames`; `fixed_tia_102_baba_encoder_HighPassFilter_step`.

### `decode_frame` (fixed D-STAR synthesis) [@ANCHOR: ham_digital_modes:fixed_dstar_synthesis_DStarSynthesisDecoder_decode_frame]

Decodes one logical 72-bit D-STAR frame into 20 ms of Q16.16 PCM (`N` samples). It runs `parse_frame` (FEC and de-whitening), classifies `b0`, and for speech frames under the default `Concealing` policy delegates
to `decode_concealing`. Otherwise damaged frames (more than 3 corrected errors, or reserved codes 125 and 127 under the chip policy) repeat the previous parameters up to three times, then mute and reinitialize; good frames are
dequantized and synthesized, and tone frames go to the fixed `ToneSynthesizer` (single tone, DTMF, or silence for unidentified dual-tone codes).

| Argument | Type | Meaning |
|---|---|---|
| `logical_frame` | `u128` | 72-bit logical frame (from `wire_bytes_to_frame`) |

**Returns:** `Option<[i64; N]>`, Q16.16 samples; `None` when the synthesizer rejects the parameter lengths or a repeat is requested before any real frame has run.
**Errors:** none returned.
**Special concerns:** stateful (decoder state, synthesizer, repeat counter); one decoder per stream; the policy is set with `with_error_policy`.
**Signature:** `pub fn decode_frame(&mut self, logical_frame: u128) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `ham_digital_modes_mbe:ErrorPolicy_is_bad`.

### `decode_concealing` (fixed D-STAR synthesis) [@ANCHOR: ham_digital_modes:fixed_dstar_synthesis_DStarSynthesisDecoder_decode_concealing]

The concealing path of the fixed D-STAR decoder. It dequantizes the frame as received and with each single-bit flip of the 11 correctable raw bits (38 to 48), each against a copy of the state, builds a `Descriptor` for each
speech reading and asks `Concealer::decide` (with the corrected-error count of both code words). `Accept(i)` commits that reading's state and synthesizes it; `Repeat` either resets the decoder and returns silence,
returns silence when the scale is zero, or replays the previous frame faded by the scale.

| Argument | Type | Meaning |
|---|---|---|
| `parsed` | `&ParsedFrame` | Parsed frame: `d`, `epsilon_c0`, `epsilon_c1` |

**Returns:** `Option<[i64; N]>` of Q16.16 PCM.
**Errors:** none returned.
**Special concerns:** private; only for speech frames; the default policy, so the decoder fades instead of muting abruptly.
**Signature:** `fn decode_concealing(&mut self, parsed: &ParsedFrame) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_general_concealment_Concealer_decide`.

### `decode_frame` (fixed AMBE+2 synthesis) [@ANCHOR: ham_digital_modes:fixed_ambe_plus_2_synthesis_AmbePlus2SynthesisDecoder_decode_frame]

Decodes one logical 72-bit AMBE+2 frame into 20 ms of Q16.16 PCM. Speech frames use `decode_concealing` under the default policy; otherwise a damaged speech frame repeats (the chip policy still runs the gain recursion on the damaged frame) and after three repeats mutes and
reinitializes. Erasure frames repeat the previous frame, silence frames give zeros, and tone frames (single tone, DTMF, call-progress dial, ring, busy) go through the fixed tone synthesizer; reserved tones give silence.

| Argument | Type | Meaning |
|---|---|---|
| `logical_frame` | `u128` | 72-bit logical frame (from `interleaved_to_frame`) |

**Returns:** `Option<[i64; N]>`, `None` on a rejected parameter length or a repeat before any real frame.
**Errors:** none returned.
**Special concerns:** stateful; one decoder per stream.
**Signature:** `pub fn decode_frame(&mut self, logical_frame: u128) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_ambe_plus_2_decode_dequantize`.

### `decode_concealing` (fixed AMBE+2 synthesis) [@ANCHOR: ham_digital_modes:fixed_ambe_plus_2_synthesis_AmbePlus2SynthesisDecoder_decode_concealing]

The concealing path for AMBE+2 speech frames, as for D-STAR but with 9 correctable raw bits (35 to 43). It dequantizes the received frame and each single-bit flip against copies of the state, makes `Descriptor`s and lets
`Concealer::decide` pick a reading or a (possibly faded, possibly resetting) repeat.

| Argument | Type | Meaning |
|---|---|---|
| `parsed` | `&ParsedFrame` | Parsed frame with the corrected-error counts |

**Returns:** `Option<[i64; N]>`.
**Errors:** none.
**Special concerns:** private; speech frames only.
**Signature:** `fn decode_concealing(&mut self, parsed: &ParsedFrame) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_general_concealment_Concealer_decide`.

### `decode_frame` (float D-STAR synthesis) [@ANCHOR: ham_digital_modes:float_dstar_synthesis_DStarSynthesisDecoder_decode_frame]

The float D-STAR bits-to-PCM decoder for one logical frame, returning 20 ms of `f64` samples. It follows mbelib's bad-frame policy (a speech frame with more than 3 corrected errors reuses the previous parameters
without touching the predictor state, after 3 in a row it mutes and reinitializes), the default concealing path for speech frames, the chip policy's reserved-code handling, and tone synthesis.

| Argument | Type | Meaning |
|---|---|---|
| `logical_frame` | `u128` | 72-bit logical frame |

**Returns:** `Option<[f64; N]>`.
**Errors:** none returned.
**Special concerns:** stateful.
**Signature:** `pub fn decode_frame(&mut self, logical_frame: u128) -> Option<[f64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_dstar_synthesis_DStarSynthesisDecoder_decode_frame`.

### `decode_concealing` (float D-STAR synthesis) [@ANCHOR: ham_digital_modes:float_dstar_synthesis_DStarSynthesisDecoder_decode_concealing]

Float concealing decoder for D-STAR speech frames: candidate readings from the 11 correctable bits, `Descriptor`s, `Concealer::decide`, then accept or a faded repeat or reset. It is the reference for the fixed one.

| Argument | Type | Meaning |
|---|---|---|
| `parsed` | `&ParsedFrame` | Parsed frame with `epsilon` counts |

**Returns:** `Option<[f64; N]>`.
**Errors:** none.
**Special concerns:** private.
**Signature:** `fn decode_concealing(&mut self, parsed: &ParsedFrame) -> Option<[f64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `float_concealment_Concealer_decide`.

### `decode_frame` (float AMBE+2 synthesis) [@ANCHOR: ham_digital_modes:float_ambe_plus_2_synthesis_AmbePlus2SynthesisDecoder_decode_frame]

The float AMBE+2 decoder for one logical frame (20 ms of `f64` PCM): parse, classify, concealing path for speech, otherwise the mbelib/chip bad-frame policy, erasure repeat, silence, and tone synthesis for DTMF, single and call-progress tones.

| Argument | Type | Meaning |
|---|---|---|
| `logical_frame` | `u128` | 72-bit logical frame |

**Returns:** `Option<[f64; N]>`.
**Errors:** none returned.
**Special concerns:** stateful.
**Signature:** `pub fn decode_frame(&mut self, logical_frame: u128) -> Option<[f64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_ambe_plus_2_synthesis_AmbePlus2SynthesisDecoder_decode_frame`.

### `decode_concealing` (float AMBE+2 synthesis) [@ANCHOR: ham_digital_modes:float_ambe_plus_2_synthesis_AmbePlus2SynthesisDecoder_decode_concealing]

Float concealing decoder for AMBE+2 speech frames: readings for the received frame and the 9 correctable single-bit flips (35 to 43), `Concealer::decide`, then accept or faded repeat or reset.

| Argument | Type | Meaning |
|---|---|---|
| `parsed` | `&ParsedFrame` | Parsed frame |

**Returns:** `Option<[f64; N]>`.
**Errors:** none.
**Special concerns:** private.
**Signature:** `fn decode_concealing(&mut self, parsed: &ParsedFrame) -> Option<[f64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `float_concealment_Concealer_decide`.

### `Concealer::decide` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_concealment_Concealer_decide]

Chooses among the candidate readings of one frame. `candidates[i] = (flips, descriptor)`: the number of raw bits flipped from the received frame (candidate 0 is as received) and the reading's `Descriptor` (`None` if it is not
speech). It updates the bit-error-rate estimate (Q32) from `epsilon / 47`; with no errors and a quiet estimate it accepts candidate 0. Otherwise each candidate costs `flips * ln((1-p)/p)` plus the continuity cost against the previous frame plus
`error_suspicion * epsilon`; the cheapest wins if within the repeat cost, else the previous frame repeats with a fade (`fade_per_frame^repeats`, zero when under 0.03) and a reset after `reset_after` (30) repeats.

| Argument | Type | Meaning |
|---|---|---|
| `candidates` | `&[(u32, Option<Descriptor>)]` | Readings: bit flips and descriptor |
| `epsilon` | `u32` | Errors corrected by the channel code in this frame |

**Returns:** `Decision::Accept(index)` or `Decision::Repeat { scale_q16, reset }`.
**Errors:** none.
**Special concerns:** stateful (previous descriptor, BER, repeat count); all Q16.16 or Q32 integer arithmetic, with `ConcealParams::default()` equal to the float defaults.
**Signature:** `pub fn decide(&mut self, candidates: &[(u32, Option<Descriptor>)], epsilon: u32) -> Decision`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `float_concealment_Concealer_decide`.

### `Descriptor::new` (fixed concealment) [@ANCHOR: ham_digital_modes:fixed_general_concealment_Descriptor_new]

Builds the compact description of a decoded frame that the continuity prior compares: the fundamental `w0_q16`, the overall level in dB (RMS of the harmonic amplitudes, Q16.16), a 16-point spectral shape in dB sampled across
the harmonics, and an 8-band voicing pattern. `voiced` and `ml_q16` are indexed by harmonic starting at 1 (index 0 unused).

| Argument | Type | Meaning |
|---|---|---|
| `w0_q16` | `i32` | Fundamental, Q16.16 |
| `voiced` | `&[bool]` | Voiced flag per harmonic |
| `ml_q16` | `&[i32]` | Amplitude per harmonic, Q16.16 |

**Returns:** `Descriptor`.
**Errors:** divides by the harmonic count; `ml_q16` must have at least two entries (one harmonic) or it panics.
**Special concerns:** pure.
**Signature:** `pub fn new(w0_q16: i32, voiced: &[bool], ml_q16: &[i32]) -> Self`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_general_concealment_Concealer_decide`.

### `Concealer::decide` (float) [@ANCHOR: ham_digital_modes:float_concealment_Concealer_decide]

The float reference of the concealment decision: `candidates[i] = (flips, descriptor)` where `flips` is the number of raw bits changed from the received frame (candidate 0 is as received, `None` if not a speech frame) and `epsilon` is the
total corrected-error count. It estimates the bit error rate from the 47 protected bits, accepts the received frame when there is no evidence of errors, otherwise picks the cheapest candidate (flip cost, continuity cost, error suspicion) or repeats with a fade.

| Argument | Type | Meaning |
|---|---|---|
| `candidates` | `&[(u32, Option<Descriptor>)]` | Readings |
| `epsilon` | `u32` | Errors corrected in the received frame |

**Returns:** `Decision`.
**Errors:** none.
**Special concerns:** stateful, f64.
**Signature:** `pub fn decide(&mut self, candidates: &[(u32, Option<Descriptor>)], epsilon: u32) -> Decision`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_general_concealment_Concealer_decide`.

### `DecoderState::decode_parameters` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_decode_DecoderState_decode_parameters]

Turns eight received TIA-102 code vectors into the frame's decoded parameters. It FEC-decodes the vectors (the standard's demodulate-then-decode, or the DVSI chip framing when the state was built for chip comparison),
estimates the error rate (`estimate_errors_q16`, carrying the previous rate), reads `b0`, and returns `Mute` or `Repeat` when the error statistics or an invalid `b0` call for it. Otherwise it dequantizes the fundamental,
derives `L_hat` and `K_hat`, de-prioritizes the bits, decodes the per-harmonic voicing and reconstructs the spectral amplitudes against the previous frame.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut DecoderState` | Holds the previous `L_hat`, amplitudes and error rate |
| `c` | `[u32; 8]` | The eight received code vectors |

**Returns:** `Option<FrameOutcome>`: `Mute`, `Repeat`, or `Decoded(DecodedParameters)`; `None` when a bit-allocation or reconstruction step fails.
**Errors:** none raised; `None` is the failure signal.
**Special concerns:** it updates the error-rate state but not the amplitude history, which `decode_frame` or `advance_history` commits; pure integer.
**Signature:** `pub fn decode_parameters(&mut self, c: [u32; 8]) -> Option<FrameOutcome>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_decode.rs` (matches float exactly); `fixed_tia_102_baba_decode_DecoderState_decode_frame`.

### `DecoderState::decode_frame` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_decode_DecoderState_decode_frame]

Decodes eight code vectors to 20 ms of Q16.16 PCM. It calls `decode_parameters`; a `Repeat` outcome synthesizes the previous frame again, `Mute` produces the comfort-noise frame (random values in -5 to 5), and a
decoded frame is synthesized with `synthesize_frame`, after which `l_hat_prev` and the previous amplitudes are committed for the next frame.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `[u32; 8]` | Received code vectors |

**Returns:** `Option<[i64; N]>`, 160 samples of Q16.16 PCM; `None` if the parameters cannot be decoded or a repeat is asked for before any frame has run.
**Errors:** none raised.
**Special concerns:** stateful; one decoder per stream.
**Signature:** `pub fn decode_frame(&mut self, c: [u32; 8]) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_decode.rs`; `fixed_tia_102_baba_decode_DecoderState_decode_parameters`.

### `MbeSynthesizer::new` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_mbe_synthesis_MbeSynthesizer_new]

Creates the mode-independent fixed MBE synthesizer that D-STAR and AMBE+2 share. It builds a TIA-102 `SynthesisState` and sets its unvoiced gain to `UNVOICED_GAIN_Q16_16` (0.87, tuned against the chip's long-term band levels), with the
previous error rate and the two-sample lift history at zero.

| Argument | Type | Meaning |
|---|---|---|
| none | | |

**Returns:** `MbeSynthesizer`.
**Errors:** none.
**Special concerns:** one synthesizer per stream; a decoder mute re-creates it.
**Signature:** `pub fn new() -> Self`
**See also:** test in `tests/integration/ambe_fixed_dstar_synthesis.rs`; `float_mbe_synthesis_MbeSynthesizer_synthesize_speech`.

### `MbeSynthesizer::lift` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_mbe_synthesis_MbeSynthesizer_lift]

The high-frequency lift applied to every output frame: each output sample is `x + 0.10 * (x - 2 x[-1] + x[-2])` (the second difference weighted by `HIGH_LIFT_WEIGHT_Q16_16`, 6554), with saturating arithmetic. With the unvoiced gain it brings the
decoder's long-term band levels closer to the chip's. The two-sample history carries across frames.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `[i64; N]` | One synthesized frame, Q16.16 |

**Returns:** `[i64; N]`, the lifted frame.
**Errors:** none.
**Special concerns:** private; stateful (`lift_history`), so frames must be lifted in order and exactly once; repeats are lifted too.
**Signature:** `fn lift(&mut self, frame: [i64; N]) -> [i64; N]`
**See also:** test in `tests/integration/ambe_fixed_dstar_synthesis.rs`; `float_mbe_synthesis_MbeSynthesizer_lift`.

### `MbeSynthesizer::synthesize_speech` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_mbe_synthesis_MbeSynthesizer_synthesize_speech]

Synthesizes one speech frame from dequantized parameters. `voiced` and `ml_q16` are indexed by harmonic starting at 1 (index 0 is padding). It estimates the error state from the two Golay blocks' corrected-error counts (the other vectors count as zero),
runs `SynthesisState::synthesize_frame` (enhancement, smoothing, voiced and unvoiced synthesis) on harmonics 1 and up, and applies `lift`.

| Argument | Type | Meaning |
|---|---|---|
| `w0_q32` | `i64` | Fundamental, radians per sample, Q32 |
| `voiced` | `&[bool]` | Voicing per harmonic (index 0 unused) |
| `ml_q16` | `&[i32]` | Amplitudes per harmonic, Q16.16 (index 0 unused) |
| `epsilon_c0`, `epsilon_c1` | `u32` | Errors corrected in the two Golay blocks |

**Returns:** `Option<[i64; N]>`; `None` when the two slices differ in length or have fewer than two entries.
**Errors:** none raised.
**Special concerns:** stateful (error rate, synthesis history, lift history).
**Signature:** `pub fn synthesize_speech(&mut self, w0_q32, voiced, ml_q16, epsilon_c0, epsilon_c1) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_fixed_dstar_synthesis.rs` (speech-SNR decline test); `float_mbe_synthesis_MbeSynthesizer_synthesize_speech`.

### `MbeSynthesizer::lift` (float) [@ANCHOR: ham_digital_modes:float_mbe_synthesis_MbeSynthesizer_lift]

The float form of the output high-frequency lift: `x + HIGH_LIFT_WEIGHT * (x - 2 x[-1] + x[-2])` per sample, with a two-sample history kept between frames. It is the reference the fixed `lift` follows.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `[f64; N]` | One synthesized frame |

**Returns:** `[f64; N]`.
**Errors:** none.
**Special concerns:** private; stateful, in-order.
**Signature:** `fn lift(&mut self, frame: [f64; N]) -> [f64; N]`
**See also:** test in `tests/integration/ambe_fixed_dstar_synthesis.rs`; `fixed_general_mbe_synthesis_MbeSynthesizer_lift`.

### `MbeSynthesizer::errors_for` (float) [@ANCHOR: ham_digital_modes:float_mbe_synthesis_MbeSynthesizer_errors_for]

Builds the frame error statistics for the smoothing stages from the two Golay corrected-error counts: it calls `estimate_errors` with `[epsilon_c0, epsilon_c1, 0, 0, 0, 0, 0]` and the previous running rate, stores the new
rate for the next frame and returns the `FrameErrors`.

| Argument | Type | Meaning |
|---|---|---|
| `epsilon_c0`, `epsilon_c1` | `u32` | Errors corrected in the two code words |

**Returns:** `FrameErrors` (including the smoothed `rate`).
**Errors:** none.
**Special concerns:** private; mutates `error_rate_prev`.
**Signature:** `fn errors_for(&mut self, epsilon_c0: u32, epsilon_c1: u32) -> FrameErrors`
**See also:** test in `tests/integration/ambe_fixed_dstar_synthesis.rs`; `float_mbe_synthesis_MbeSynthesizer_synthesize_speech`.

### `MbeSynthesizer::synthesize_speech` (float) [@ANCHOR: ham_digital_modes:float_mbe_synthesis_MbeSynthesizer_synthesize_speech]

Synthesizes one speech frame in floating point: `voiced` and `ml` are indexed by harmonic from 1 (index 0 unused), as D-STAR and AMBE+2 parameter structures carry them. It computes the error statistics with `errors_for`,
runs the shared `SynthesisState::synthesize_frame` on harmonics 1 and up, and applies `lift`.

| Argument | Type | Meaning |
|---|---|---|
| `w0` | `f64` | Fundamental, radians per sample |
| `voiced` | `&[bool]` | Voicing per harmonic |
| `ml` | `&[f64]` | Amplitudes per harmonic |
| `epsilon_c0`, `epsilon_c1` | `u32` | Corrected errors in the two Golay blocks |

**Returns:** `Option<[f64; N]>`; `None` on a length mismatch or fewer than two entries.
**Errors:** none raised.
**Special concerns:** stateful.
**Signature:** `pub fn synthesize_speech(&mut self, w0, voiced, ml, epsilon_c0, epsilon_c1) -> Option<[f64; N]>`
**See also:** test in `tests/integration/ambe_fixed_dstar_synthesis.rs`; `fixed_general_mbe_synthesis_MbeSynthesizer_synthesize_speech`.

### `UnvoicedState::synthesize` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_unvoiced_synthesis_UnvoicedState_synthesize]

Synthesizes the frame's own unvoiced speech component `s_uv(n)` (Eq. 117 to 126) as Q16.16 samples and advances the overlap-add history. It builds the rescaled noise spectrum (`unvoiced_spectrum_q16`),
inverse-transforms it (`unvoiced_time_domain_q16`), and blends the previous and current time-domain signals with the synthesis window, dividing by the sum of squared windows.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | Shared noise window for the current frame |
| `omega0_tilde_q32` | `i64` | Fundamental, Q32 |
| `voiced` | `&[bool]` | Voicing per harmonic from 1 |
| `spectral_amplitudes_q16` | `&[i32]` | Amplitudes per harmonic, Q16.16 |

**Returns:** `Option<[i32; N]>`, 160 samples; `None` if `voiced` and amplitudes differ in length.
**Errors:** none raised.
**Special concerns:** stateful (previous time-domain signal, 256 values); the noise state is owned by the caller and shared with voiced synthesis.
**Signature:** `pub fn synthesize(&mut self, noise, omega0_tilde_q32, voiced, spectral_amplitudes_q16) -> Option<[i32; N]>`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `fixed_general_unvoiced_synthesis_unvoiced_spectrum_q16`.

### `unvoiced_spectrum_q16` [@ANCHOR: ham_digital_modes:fixed_general_unvoiced_synthesis_unvoiced_spectrum_q16]

Builds `U~_w(m)` (Eq. 119, 120 and 124): zero for voiced harmonics and outside every band, and for each unvoiced harmonic the noise DFT `U_w(m)` rescaled over the harmonic's bins to the enhanced amplitude. The rescale is
`bin * gamma_w * M_l / sqrt(power)` done as one wide division per component (`mul_div_wide`), never materialising the small scale factor, because that loses precision for quiet harmonics.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | Noise window |
| `omega0_tilde_q32` | `i64` | Fundamental, Q32 (sets band edges) |
| `voiced` | `&[bool]` | Voicing per harmonic |
| `spectral_amplitudes_q16` | `&[i32]` | Amplitudes per harmonic |
| `gamma_w_q16` | `i32` | Scaling coefficient, `UNVOICED_SCALING_COEFFICIENT_Q16` |

**Returns:** `Option<[ComplexQ16; 256]>`; `None` on a length mismatch.
**Errors:** none raised; bands of zero width or zero noise power stay zero.
**Special concerns:** private; `i64` Q16.16 throughout (a loud harmonic exceeds `i32` Q16.16 range).
**Signature:** `fn unvoiced_spectrum_q16(noise, omega0_tilde_q32, voiced, spectral_amplitudes_q16, gamma_w_q16) -> Option<[ComplexQ16; 256]>`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `unvoiced_dft_q16`.

### `unvoiced_dft_q16` [@ANCHOR: ham_digital_modes:fixed_general_unvoiced_synthesis_unvoiced_dft_q16]

Computes `U_w(m)` (Eq. 118): the 256-point DFT of the current frame's windowed noise sequence `u(n) * w_S(n)` for `m` in -128 to 127, summing over the 209 noise samples `n = -104..=104` with a Q16.16 twiddle table and
`i64` accumulators.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | Noise window; must cover `-104..=104` (panics otherwise) |

**Returns:** `[ComplexQ16; 256]`, bins in order `m = -128..=127`.
**Errors:** panics via `expect` if the noise window does not cover the range (cannot happen with a `NoiseState` built by `new`).
**Special concerns:** private; a direct O(256 x 209) transform, run once per frame.
**Signature:** `fn unvoiced_dft_q16(noise: &NoiseState) -> [ComplexQ16; 256]`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `float_tia_102_baba_unvoiced_synthesis_unvoiced_dft`.

### `unvoiced_time_domain_q16` [@ANCHOR: ham_digital_modes:fixed_general_unvoiced_synthesis_unvoiced_time_domain_q16]

Computes `u~_w(n)` (Eq. 125): the 256-point inverse DFT of `U~_w(m)` for `n` in -128 to 127, dividing by 256. Only the real part is kept, as in the float sibling; the imaginary part is zero mathematically because
the spectrum is conjugate-symmetric.

| Argument | Type | Meaning |
|---|---|---|
| `spectrum` | `&[ComplexQ16; 256]` | The rescaled spectrum from `unvoiced_spectrum_q16` |

**Returns:** `[i64; 256]`, Q16.16 samples for `n = -128..=127`.
**Errors:** none.
**Special concerns:** private; direct O(256 x 256) transform per frame.
**Signature:** `fn unvoiced_time_domain_q16(spectrum: &[ComplexQ16; 256]) -> [i64; 256]`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `time_domain_at_q16`.

### `time_domain_at_q16` [@ANCHOR: ham_digital_modes:fixed_general_unvoiced_synthesis_time_domain_at_q16]

Reads sample `n` (-128 to 127) from a stored 256-sample time-domain signal, returning zero outside that range. The overlap-add in `UnvoicedState::synthesize` uses it so the previous and current signals can be indexed
across the frame boundary without bounds checks.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i64; 256]` | Time-domain signal |
| `n` | `i32` | Sample index, -128 to 127 |

**Returns:** `i64`, the sample, or 0 outside the range.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn time_domain_at_q16(samples: &[i64; 256], n: i32) -> i64`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `unvoiced_time_domain_q16`.

### `unvoiced_dft` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_unvoiced_synthesis_unvoiced_dft]

The float `U_w(m)` (Eq. 118): the 256-point DFT of the windowed noise sequence `u(n) w_S(n)` for `m` in -128 to 127. That range is offset by one bin from the pitch refinement's `S_w(m)` (-127 to 128); the source notes this is a real difference between the
standard's Eq. 29 and Eq. 118, not a slip.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | Noise window for this frame |

**Returns:** `[Complex; 256]`.
**Errors:** none.
**Special concerns:** private; the reference for `unvoiced_dft_q16`.
**Signature:** `fn unvoiced_dft(noise: &NoiseState) -> [Complex; 256]`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `fixed_general_unvoiced_synthesis_unvoiced_dft_q16`.

### `unvoiced_scaling_coefficient_uncached` [@ANCHOR: ham_digital_modes:float_tia_102_baba_unvoiced_synthesis_unvoiced_scaling_coefficient_uncached]

Computes the constant scaling coefficient of Eq. 120 from the two windows: `sum(w_R) * sqrt(sum(w_S^2) / sum(w_R^2))`, summing the refinement window over -110 to 110 and the synthesis window over -104 to 104. The public
`unvoiced_scaling_coefficient` caches it in a `OnceLock`. The fixed port uses the precomputed constant `UNVOICED_SCALING_COEFFICIENT_Q16` (9610413, about 146.6433, agreeing to 1 part in 170,000).

| Argument | Type | Meaning |
|---|---|---|
| none | | |

**Returns:** `f64`, about 146.64.
**Errors:** none.
**Special concerns:** private; a test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs` cites it (the cached public function is its cached form).
**Signature:** `fn unvoiced_scaling_coefficient_uncached() -> f64`
**See also:** test in `tests/integration/ambe_fixed_unvoiced_synthesis.rs`; `unvoiced_scaling_coefficient`.

### `VoicedState::synthesize` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_voiced_synthesis_VoicedState_synthesize]

Synthesizes the frame's voiced speech component `s_v(n)` (Eq. 127 to 141) as Q16.16 samples, advancing the phase tracking. Harmonic phases `psi_l` and `phi_l` are kept as wrapping `u32` phases (one turn is 2^32),
so the unbounded accumulation of the float version cannot overflow; the dither term for higher harmonics is `(unvoiced count / L) * phase_dither(l)`. It then sums, for each harmonic up to `max(L_prev, L_curr)`, the
previous and current frame's contributions, depending on whether each was voiced.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | Noise window; must already reflect the current frame (shared with the unvoiced synthesis) |
| `omega0_curr_q32` | `i64` | Current fundamental, Q32 |
| `voiced` | `&[bool]` | Voicing per harmonic from 1 |
| `spectral_amplitudes_q16` | `&[i32]` | Amplitudes per harmonic, Q16.16 |

**Returns:** `Option<[i32; N]>`; `None` if the slices differ in length or exceed `MAX_HARMONICS`.
**Errors:** none raised.
**Special concerns:** stateful (phases, previous parameters); call once per frame in order.
**Signature:** `pub fn synthesize(&mut self, noise, omega0_curr_q32, voiced, spectral_amplitudes_q16) -> Option<[i32; N]>`
**See also:** test in `tests/integration/ambe_fixed_voiced_synthesis.rs`; `fixed_tia_102_baba_synthesis_SynthesisState_synthesize_core`.

### `SynthesisState::finalize_parameters` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_synthesis_SynthesisState_finalize_parameters]

Sections 8 and 9 (Eq. 105 to 116): turns reconstructed amplitudes into the final ones. It enhances the amplitudes, updates the local energy `S_E`, makes the adaptive voicing threshold and smooths the voiced/unvoiced
decisions, updates the amplitude threshold `tau_M`, computes the smoothing scale `gamma_M` and applies it, then remembers the result so a repeated frame can reuse it.

| Argument | Type | Meaning |
|---|---|---|
| `reconstructed_amplitudes_q16` | `&[i32]` | Unenhanced amplitudes, Q16.16 |
| `omega0_tilde_q32` | `i64` | Fundamental, Q32 |
| `decoded_voiced` | `&[bool]` | Decoded voicing decisions |
| `errors` | `&FrameErrorsQ16` | Frame error statistics |

**Returns:** `Option<(Vec<bool>, Vec<i32>)>`: smoothed voicing and final amplitudes; `None` on a length mismatch.
**Errors:** none raised.
**Special concerns:** private; mutates `s_e`, `tau_m` and `last_final_amplitudes`.
**Signature:** `fn finalize_parameters(&mut self, reconstructed_amplitudes_q16, omega0_tilde_q32, decoded_voiced, errors) -> Option<(Vec<bool>, Vec<i32>)>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_synthesis.rs` (includes the case where `gamma_M` engages); `synthesize_core`.

### `SynthesisState::synthesize_core` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_synthesis_SynthesisState_synthesize_core]

Section 11 (Eq. 117 to 142): advances the shared noise generator once per frame (not on the first frame), runs the unvoiced and voiced synthesizers, applies the unvoiced gain (a rounded multiply, skipped when exactly 1.0) and sums
the two halves into `i64` Q16.16 (Eq. 142). The sum stays `i64` rather than being narrowed to `i32`.

| Argument | Type | Meaning |
|---|---|---|
| `omega0_tilde_q32` | `i64` | Fundamental, Q32 |
| `voiced` | `&[bool]` | Final voicing per harmonic |
| `final_amplitudes_q16` | `&[i32]` | Final amplitudes, Q16.16 |

**Returns:** `Option<[i64; N]>`, 160 samples; `None` if either synthesizer rejects the lengths.
**Errors:** none raised.
**Special concerns:** private; stateful (noise window, phase and overlap history). Used by `synthesize_frame` and the repeated-frame paths.
**Signature:** `fn synthesize_core(&mut self, omega0_tilde_q32, voiced, final_amplitudes_q16) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_synthesis.rs`; `finalize_parameters`.

## Fixed and float AMBE quantizers, reconstruction and wire decode anchored in slice 8

These are the shared MBE quantizer (the inverse of the decoder), the TIA-102 quantizers and reconstruction chain, and the RATET(27) frame decoder. All are pure computations (state is
passed in explicitly), with no I/O, locks or transmitter involvement; the fixed versions are Q16.16 integer code that the tests compare with the float versions on thousands of random frames and on real speech.

## Fixed and float AMBE quantizers, reconstruction and wire decode anchored in slice 8

### `decode_frame` (RATET27 wire) [@ANCHOR: ham_digital_modes:dvsi_p25fec_frame_decode_frame]

Decodes a RATET(27) channel frame, the DVSI chip's 144-bit `CHAND` field, into all eight confirmed sub-blocks. The 18 bytes are unpacked MSB-first into 144 wire bits, then each block is decoded with `decode_block`: four Golay blocks (`g0` to `g3`), three Hamming blocks
(`u4` to `u6`) and the raw unprotected field `c7`. Each result carries the decoded value and its FEC distance (corrected-bit count; always 0 for `c7`).

| Argument | Type | Meaning |
|---|---|---|
| `wire_bytes` | `&[u8; 18]` | The frame bytes starting at the packet's `BITS_OFFSET` |

**Returns:** `Ratet27Frame` (`g0`..`g3`, `u4`..`u6`, `c7` as `DecodedBlock { value, distance }`); helpers on it give `total_distance`, `dtmf_digit` and `is_dtx_silence`.
**Errors:** none; uncorrectable blocks return the nearest codeword and a nonzero distance.
**Special concerns:** pure; it does not classify `VOICE_ACTIVE` (not possible from `g0` alone) and does no `PKT_CHANFMT` parsing.
**Signature:** `pub fn decode_frame(wire_bytes: &[u8; 18]) -> Ratet27Frame`
**See also:** tests in `src/ambe/dvsi_p25fec/frame.rs` (a real captured DTMF frame and a real DTX silence frame).

### `Concealer::continuity_cost_q16` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_concealment_Concealer_continuity_cost_q16]

Cost, in nats as Q16.16, of a candidate reading given the previous accepted frame; `decide` adds it to the bit-flip cost. With no previous frame it is zero. Otherwise it sums level change in dB over `level_scale`, spectral-shape RMS difference
over `shape_scale`, a fixed cost per differing voicing band, and (when both frames are voiced) the absolute log-ratio of the pitches over `pitch_scale`. Each scale is widened by `1 + widen_per_repeat * repeats`, so the prior loosens as repeats accumulate.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `&Descriptor` | Candidate frame description |

**Returns:** `i64`, cost, Q16.16.
**Errors:** none.
**Special concerns:** private; reads the stored previous descriptor and repeat count; pure otherwise.
**Signature:** `fn continuity_cost_q16(&self, c: &Descriptor) -> i64`
**See also:** test in `tests/integration/ambe_error_policy.rs` (the concealment policy test); `fixed_general_concealment_Concealer_decide`.

### `quantize_speech` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_mbe_encode_quantize_speech]

The fixed-point mode-independent quantizer of one frame's MBE speech parameters (D-STAR and AMBE+2), the inverse of `dequantize_speech` using the decoder's exact integer prediction terms. It chooses `b1`, the voicing pattern agreeing best with the target (amplitude-weighted),
`b2` the nearest gain delta, then DCTs the zero-mean log-amplitude residual in four blocks to find the PRBA vectors `b3` and `b4` and the four higher-order indices `b5` to `b8` by nearest-row search.

| Argument | Type | Meaning |
|---|---|---|
| `target` | `&SpeechTarget` | `l`, `vuv_f0_q16`, per-harmonic `voiced`, linear `ml_q16` (as V/UV weights) and `log2_ml_q16` (index 0 unused) |
| `prev` | `&PrevState` | Mirror of the decoder state (`l`, `log2_ml_q16`, `gamma_q16`) |
| `tables` | `&ModeTables` | Mode tables (V/UV, DG, PRBA24/58, LMPRBL, HOC) and the decoder constants |

**Returns:** `QuantizedSpeech` (`b1` to `b8`).
**Errors:** none raised; `target` slices must have length `l + 1`.
**Special concerns:** pure; O(table sizes); the agreement with the float quantizer is measured in `tests/integration/ambe_fixed_mbe_encode.rs`.
**Signature:** `pub fn quantize_speech(target: &SpeechTarget, prev: &PrevState, tables: &ModeTables) -> QuantizedSpeech`
**See also:** tests in `tests/integration/ambe_fixed_mbe_encode.rs`; `fixed_general_mbe_encode_nearest`, `fixed_mbe_encode_analyze_and_quantize`.

### `nearest` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_mbe_encode_nearest]

Finds the row of a Q16.16 codebook closest to a target vector: the index of the minimum squared distance over the first `used` columns, accumulated in `i64`. With `only_even` set it skips odd rows (D-STAR `b8` only carries even indices). The first row wins ties.
`quantize_speech` uses it for the PRBA and higher-order searches.

| Argument | Type | Meaning |
|---|---|---|
| `table` | `&[[i32; N]]` | Codebook rows |
| `target` | `&[i32; N]` | Target vector |
| `used` | `usize` | Number of leading columns compared |
| `only_even` | `bool` | Consider even rows only |

**Returns:** `u32`, the row index (0 for an empty table).
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn nearest<const N: usize>(table: &[[i32; N]], target: &[i32; N], used: usize, only_even: bool) -> u32`
**See also:** tests in `tests/integration/ambe_fixed_mbe_encode.rs`; `float_mbe_encode_nearest`.

### `prev_at` (fixed encoder) [@ANCHOR: ham_digital_modes:fixed_general_mbe_encode_prev_at]

Reads the previous frame's log2 amplitude `log2_ml_q16[idx]` for the prediction, as the decoder does: index 0 reads index 1 (mbelib sets the previous `log2Ml[0]` to `log2Ml[1]`), and an index past the end reads the last element, because the previous frame's `L` can differ
from this frame's. An empty slice gives 0. The result is widened to `i64`.

| Argument | Type | Meaning |
|---|---|---|
| `log2_ml_q16` | `&[i32]` | Previous frame's log2 amplitudes, Q16.16 |
| `idx` | `usize` | Harmonic index (interpolation position) |

**Returns:** `i64`.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn prev_at(log2_ml_q16: &[i32], idx: usize) -> i64`
**See also:** tests in `tests/integration/ambe_fixed_mbe_encode.rs`; `fixed_general_mbe_speech_prev_at`.

### `quantize_speech` (float) [@ANCHOR: ham_digital_modes:float_mbe_encode_quantize_speech]

The float reference quantizer: the same structure as the fixed one, taking linear amplitudes and computing `ln(m) / 0.693` inside (the decoder's constant). It panics if any `target.ml[1..=l]` is non-finite, so a NaN amplitude cannot silently be floored and quantized into a confident-looking frame.

| Argument | Type | Meaning |
|---|---|---|
| `target` | `&SpeechTarget` | `l`, `w0`, `vuv_f0`, `voiced`, `ml` (index 0 unused) |
| `prev` | `&PrevState` | Mirror of the decoder state |
| `tables` | `&ModeTables` | Mode tables and decoder constants |

**Returns:** `QuantizedSpeech` (`b1` to `b8`).
**Errors:** panics on a non-finite amplitude.
**Special concerns:** pure.
**Signature:** `pub fn quantize_speech(target: &SpeechTarget, prev: &PrevState, tables: &ModeTables) -> QuantizedSpeech`
**See also:** test in `tests/integration/ambe_float_quantizer_round_trip.rs` (inverts the decoder over random indices); `fixed_general_mbe_encode_quantize_speech`.

### `nearest` (float) [@ANCHOR: ham_digital_modes:float_mbe_encode_nearest]

Row of an `f64` codebook nearest a target vector by squared distance over the first `used` columns; odd rows are skipped when `only_even` is set, and the first row wins ties. The float counterpart of the fixed `nearest`.

| Argument | Type | Meaning |
|---|---|---|
| `table` | `&[[f64; N]]` | Codebook rows |
| `target` | `&[f64; N]` | Target |
| `used` | `usize` | Leading columns compared |
| `only_even` | `bool` | Even rows only |

**Returns:** `u32`, the row index.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn nearest<const N: usize>(table: &[[f64; N]], target: &[f64; N], used: usize, only_even: bool) -> u32`
**See also:** test in `tests/integration/ambe_float_quantizer_round_trip.rs`; `fixed_general_mbe_encode_nearest`.

### `prev_at` (float encoder) [@ANCHOR: ham_digital_modes:float_mbe_encode_prev_at]

The previous frame's `log2Ml` at a harmonic index for the prediction, with index 0 read as index 1 and an index past the end clamped to the last element (0.0 if empty), matching the decoder.

| Argument | Type | Meaning |
|---|---|---|
| `prev` | `&PrevState` | Mirror of the decoder state |
| `idx` | `usize` | Index |

**Returns:** `f64`.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn prev_at(prev: &PrevState, idx: usize) -> f64`
**See also:** test in `tests/integration/ambe_float_quantizer_round_trip.rs`; `fixed_general_mbe_encode_prev_at`.

### `analyze_at_pitch` (float) [@ANCHOR: ham_digital_modes:float_mbe_encode_analyze_at_pitch]

Per-harmonic voicing and amplitudes for one frame at an already-quantized pitch `w0` (rad/sample) with `l` harmonics, reusing TIA-102.BABA's analysis (`vuv::determine_voicing` and `spectral_amplitude`), whose amplitude scale is the one the shared synthesis expects. Both returned vectors are
1-indexed (index 0 unused), length `l + 1`. The fixed `analyze_at_pitch` mirrors it.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&FrameAnalysis` | The streaming analyzer's output for the frame |
| `w0` | `f64` | Quantized fundamental, radians per sample |
| `l` | `u32` | Harmonic count |
| `state` | `&mut AnalysisState` | `xi_max` and previous band decisions; updated |

**Returns:** `(Vec<bool>, Vec<f64>)`: voicing flags and amplitudes.
**Errors:** none.
**Special concerns:** mutates `state`, so frames go in order.
**Signature:** `pub fn analyze_at_pitch(frame: &FrameAnalysis, w0: f64, l: u32, state: &mut AnalysisState) -> (Vec<bool>, Vec<f64>)`
**See also:** test `fixed_voicing_and_amplitudes_match_float_on_real_speech_q30_omega0`; `fixed_mbe_encode_analyze_at_pitch`.

### `dequantize_speech` (fixed) [@ANCHOR: ham_digital_modes:fixed_general_mbe_speech_dequantize_speech]

The fixed-point speech branch shared by the AMBE+2 and D-STAR dequantizers. Given the caller's resolved `l` and fundamentals, it derives per-harmonic voicing from `b1` (slot `floor(h * 16 * f0)`, at most 7), updates the gain `gamma` from `b2`, rebuilds `Gm`, `Ri` and the DCT coefficients from `b3` to `b8`,
and predicts and reconstructs the log amplitudes against the previous frame, updating `state` in place exactly as the float version does.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Harmonic count |
| `w0_q16`, `w0_q32` | `i32`, `i64` | Fundamental in radians per sample, Q16.16 and Q32 |
| `vuv_w0_q16` | `i32` | Fundamental used only for the V/UV slot lookup |
| `raw` | `&RawSpeechParameters` | Indices `b1` to `b8` |
| `tables` | `&SpeechTables` | Mode tables |
| `state` | `&mut MbeDecoderState` | Previous frame's `l`, `gamma_q16`, log2 amplitudes; updated |

**Returns:** `SpeechParameters` (`l`, `w0_q16`, `w0_q32`, `voiced`, `ml_q16`).
**Errors:** none; out-of-range indices would panic on table lookup (callers pass extracted bits).
**Special concerns:** rare, expected voicing disagreement with float at floor boundaries (16 of 7056 `(harmonic, b0)` pairs; one frame in 3320 on real speech, as documented in the source).
**Signature:** `pub fn dequantize_speech(l, w0_q16, w0_q32, vuv_w0_q16, raw, tables, state) -> SpeechParameters`
**See also:** test `fixed_dequantize_matches_float_across_representative_sequences`; `fixed_dstar_decode_dequantize`.

### `prev_at` (fixed decoder) [@ANCHOR: ham_digital_modes:fixed_general_mbe_speech_prev_at]

Reads `log2_ml_q16[idx]` from the previous frame for the decoder's resampling: index 0 reads index 1, and an out-of-range index reads the last element, matching the float `.get(idx).copied().unwrap_or(*last)` behavior. It is needed because the previous frame's `L` can differ from the current one. Returns `i32`; an empty slice gives 0.

| Argument | Type | Meaning |
|---|---|---|
| `log2_ml_q16` | `&[i32]` | Previous frame's log2 amplitudes |
| `idx` | `usize` | Index |

**Returns:** `i32`.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn prev_at(log2_ml_q16: &[i32], idx: usize) -> i32`
**See also:** test in `tests/integration/ambe_fixed_dstar.rs`; `fixed_general_mbe_encode_prev_at`.

### `analyze_and_quantize` (fixed) [@ANCHOR: ham_digital_modes:fixed_mbe_encode_analyze_and_quantize]

Analysis and quantization of one frame at an already-chosen pitch, shared by the fixed D-STAR and AMBE+2 streaming encoders. It analyses voicing and amplitudes at the decoder's own `w0` (the table entry for the chosen `b0`), converts them to the decoder's log2 domain with `target_log2_ml_q16`, and
quantizes against `prev`, the mirror of the decoder state. `w0` and the V/UV pitch are derived as the fixed decoder derives them, so the search inverts the fixed decoder.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&FrameAnalysis` | Analyzer output |
| `l` | `u32` | Harmonic count from `L_TABLE[b0]` |
| `f0_q16` | `i32` | Table fundamental in cycles per sample, Q16.16 |
| `w0_q32` | `i64` | Table fundamental, radians per sample, Q32 |
| `tables` | `&ModeTables` | Mode tables |
| `prev` | `&MbeDecoderState` | Mirror decoder state |
| `state` | `&mut AnalysisState` | Analysis history; updated |

**Returns:** `QuantizedSpeech`.
**Errors:** none.
**Special concerns:** mutates `state` only (the mirror is advanced separately by the encoder's `dequantize`).
**Signature:** `pub fn analyze_and_quantize(frame, l, f0_q16, w0_q32, tables, prev, state) -> QuantizedSpeech`
**See also:** test in `tests/integration/ambe_fixed_dstar_encoder.rs`; `fixed_dstar_encoder_Encoder_next_frame`.

### `encode_prioritized_bits` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_encode_encode_prioritized_bits]

`encode_frame` stopping before FEC: it returns the eight prioritized bit vectors `u_hat_0..u_hat_7` and the next `FrameState`. It derives `L_hat` and `K_hat` from the pitch, decides voicing and amplitudes, takes the prediction residuals against the previous state, partitions into six blocks and DCTs them, then
quantizes the gain vector and higher-order coefficients and prioritizes the bits.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Windowed DFT |
| `pitch` | `&Pitch` | Refined pitch |
| `initial_pitch_error_q16` | `i32` | `E(P_hat_I)` |
| `previous_state` | `&FrameState` | State from the previous frame |
| `sync_bit` | `bool` | Frame sync bit value |

**Returns:** `Option<([u32; 8], FrameState)>`; `None` when `L_hat` is out of range or a later step fails.
**Errors:** none raised.
**Special concerns:** pure; the caller commits the returned state.
**Signature:** `pub fn encode_prioritized_bits(frame, pitch, initial_pitch_error_q16, previous_state, sync_bit) -> Option<([u32; 8], FrameState)>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_encode.rs`; `fixed_tia_102_baba_encoder_Encoder_next_frame`.

### `encode_prioritized_bits` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_mod_encode_prioritized_bits]

The float pipeline of `encode_frame` stopping one stage earlier: it returns the prioritized bit vectors `u_hat_0..u_hat_7` (Fig. 22) before FEC and modulation, so real-chip validation can compare this crate's `u_hat` semantics with a chip's decoded values for the same PCM. The source warns that the textbook TIA-102
interleave is confirmed not to match the real RATET(27) chip's wire format, so claims about which vector carries which parameter need re-checking against the chip's own deinterleave.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | Windowed DFT |
| `omega0_hat` | `f64` | Refined fundamental |
| `initial_pitch_error` | `f64` | `E(P_hat_I)` |
| `previous_state` | `&FrameState` | Previous state |
| `sync_bit` | `bool` | Sync bit |

**Returns:** `Option<([u32; 8], FrameState)>`.
**Errors:** none raised.
**Special concerns:** pure.
**Signature:** `pub fn encode_prioritized_bits(frame, omega0_hat, initial_pitch_error, previous_state, sync_bit) -> Option<([u32; 8], FrameState)>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_encode.rs`; `fixed_tia_102_baba_encode_encode_prioritized_bits`.

### `quantize_gain_vector_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_quantize_quantize_gain_vector_q16]

Eq. 62: quantizes `G_hat_2..G_hat_6` into `(value, bits)` pairs, using the bit width from `gain_vector_bits(L, element)` and the per-`L` step size from `GAIN_BIT_ALLOCATION_STEP_Q16_16`, with saturating uniform quantization.
`G_hat_1` is quantized separately as `b2`.

| Argument | Type | Meaning |
|---|---|---|
| `g_hat_q16` | `&[i32; 6]` | Gain vector `G_hat_1..G_hat_6`, Q16.16 |
| `l` | `u32` | Harmonic count (9 to 56) |

**Returns:** `Option<[(u32, u8); 5]>`; `None` when `L` is outside 9 to 56 or a bit allocation is missing.
**Errors:** none raised.
**Special concerns:** pure.
**Signature:** `pub fn quantize_gain_vector_q16(g_hat_q16: &[i32; 6], l: u32) -> Option<[(u32, u8); 5]>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_encode.rs`; `fixed_tia_102_baba_reconstruct_reconstruct_gain_vector_q16`.

### `quantize_higher_order_coefficients_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_quantize_quantize_higher_order_coefficients_q16]

Eq. 63: quantizes every transmitted higher-order DCT coefficient in the flat `[C_1,2 ... C_6,J6]` order, each paired with its bit width. Positions whose allocation is zero bits are skipped. The step is `multiplier[bits] * sigma[k]`, with saturating uniform quantization.

| Argument | Type | Meaning |
|---|---|---|
| `dct_blocks_q16` | `&[Vec<i32>; 6]` | The six blocks' DCT coefficients, Q16.16 |
| `l` | `u32` | Harmonic count |

**Returns:** `Option<Vec<(u32, u8)>>`; `None` when the bit allocation or positions are missing, or a coefficient index is out of range.
**Errors:** none raised.
**Special concerns:** pure.
**Signature:** `pub fn quantize_higher_order_coefficients_q16(dct_blocks_q16: &[Vec<i32>; 6], l: u32) -> Option<Vec<(u32, u8)>>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_encode.rs`; `fixed_tia_102_baba_reconstruct_reconstruct_higher_order_coefficients_q16`.

### `reconstruct_gain_vector_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_reconstruct_reconstruct_gain_vector_q16]

The fixed Eq. 68: reconstructs `G_hat_1..G_hat_6`. `G_hat_1` comes from the gain quantizer level table indexed by `b2`; elements 2 to 6 are uniformly dequantized from their quantizer values with the bit width and step size for this `L`.

| Argument | Type | Meaning |
|---|---|---|
| `b2` | `u8` | Gain quantizer index |
| `gain_values` | `[u32; 5]` | Quantizer values of elements 2 to 6 |
| `l` | `u32` | Harmonic count (9 to 56) |

**Returns:** `Option<[i32; 6]>`, Q16.16; `None` for an out-of-range `b2` or `L`.
**Errors:** none raised.
**Special concerns:** pure.
**Signature:** `pub fn reconstruct_gain_vector_q16(b2: u8, gain_values: [u32; 5], l: u32) -> Option<[i32; 6]>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_reconstruct.rs`; `quantize_gain_vector_q16`.

### `inverse_gain_vector_dct_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_reconstruct_inverse_gain_vector_dct_q16]

The fixed Eq. 69 and 70: the 6-point inverse DCT that reconstructs `R_hat_1..R_hat_6` from `G_hat_1..G_hat_6`, with weight 1 for the first coefficient and 2 for the others, cosines from `cos_pi_frac` and `i64` accumulation.
Each `R_hat_i` becomes the first coefficient of block `i`.

| Argument | Type | Meaning |
|---|---|---|
| `g_hat` | `&[i32; 6]` | Gain vector, Q16.16 |

**Returns:** `[i32; 6]`, Q16.16.
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn inverse_gain_vector_dct_q16(g_hat: &[i32; 6]) -> [i32; 6]`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_reconstruct.rs`; `reconstruct_spectral_amplitudes_q16`.

### `reconstruct_higher_order_coefficients_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_reconstruct_reconstruct_higher_order_coefficients_q16]

The fixed Eq. 71 and 72: dequantizes the transmitted higher-order coefficients into six blocks whose lengths come from `L`. For each position with a nonzero bit allocation it takes the next quantizer value and dequantizes it with step `multiplier[bits] * sigma[k]`; zero-bit positions are 0.
Index 0 of each block is left for the gain-vector coefficient.

| Argument | Type | Meaning |
|---|---|---|
| `quantized_values` | `&[u32]` | Quantizer values in flat transmitted order |
| `l` | `u32` | Harmonic count |

**Returns:** `Option<[Vec<i32>; 6]>`; `None` if the allocation tables are missing, or the number of values is wrong (too few or left over).
**Errors:** none raised.
**Special concerns:** pure.
**Signature:** `pub fn reconstruct_higher_order_coefficients_q16(quantized_values: &[u32], l: u32) -> Option<[Vec<i32>; 6]>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_reconstruct.rs`; `quantize_higher_order_coefficients_q16`.

### `inverse_block_dct_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_reconstruct_inverse_block_dct_q16]

The fixed Eq. 73 and 74: the inverse DCT for a block of arbitrary length `J`, reconstructing the block's `c` values from its DCT coefficients (weight 1 for the first coefficient, 2 for the others). The six reconstructed blocks are concatenated into the `T_hat` vector of
log-amplitude residuals.

| Argument | Type | Meaning |
|---|---|---|
| `dct_coeffs` | `&[i32]` | One block's DCT coefficients, Q16.16 |

**Returns:** `Vec<i32>`, the block's values (empty for an empty input).
**Errors:** none.
**Special concerns:** pure; O(J^2).
**Signature:** `pub fn inverse_block_dct_q16(dct_coeffs: &[i32]) -> Vec<i32>`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_reconstruct.rs`; `reconstruct_spectral_amplitudes_q16`.

### `predicted_and_bias_correction_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_prediction_predicted_and_bias_correction_q16]

Computes the two terms of the spectral-amplitude prediction for harmonic `l`: the prediction `rho * ((1 - delta) log2 M_prev(floor k) + delta log2 M_prev(floor k + 1))`, with `k` the harmonic index ratio into the previous frame, and the bias correction, the same interpolation averaged over all
harmonics of the current frame, times `rho`, divided by `L_hat`. The prediction residual and the amplitude reconstruction share this one implementation so they cannot diverge.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Harmonic |
| `l_hat_curr`, `l_hat_prev` | `u32` | Harmonic counts of this and the previous frame |
| `previous_m_q16` | `&[i32]` | Previous frame's amplitudes, Q16.16 |

**Returns:** `(i32, i32)`: (prediction, bias correction), Q16.16.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn predicted_and_bias_correction_q16(l: u32, l_hat_curr: u32, l_hat_prev: u32, previous_m_q16: &[i32]) -> (i32, i32)`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_reconstruct.rs`; `reconstruct_log2_amplitude_q16`.

### `weight_q16` [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_enhancement_weight_q16]

The enhancement weight of Eq. 107 in the log domain, returning the raw weight (not yet clamped to [0.5, 1.2]; the caller clamps). With `k = R_M1 / R_M0` (bounded by Cauchy-Schwarz) the formula needs only one un-squared `R_M0`, so
`log2(weight) = 0.5 log2(M_l) + 0.25 log2(ratio)` is computed with `log2_q16_i64` and `exp2_q16`, never squaring the wide energy. A zero amplitude gives 0; a degenerate boundary case (`k` near plus or minus 1) returns 0.5 (no enhancement) rather than dividing by near zero.

| Argument | Type | Meaning |
|---|---|---|
| `m_l_q16` | `i32` | Harmonic amplitude, Q16.16 |
| `l` | `i32` | Harmonic number |
| `omega0_q32` | `i64` | Fundamental, Q32 |
| `r_m0`, `r_m1` | `i64` | Energy sums `R_M0`, `R_M1` (Eq. 105 and 106), Q16 in `i64` |

**Returns:** `i32`, the weight, Q16.16.
**Errors:** none.
**Special concerns:** private; pure.
**Signature:** `fn weight_q16(m_l_q16: i32, l: i32, omega0_q32: i64, r_m0: i64, r_m1: i64) -> i32`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_enhancement.rs`; `enhance_spectral_amplitudes_q16`.

### `frequency_bands_count` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_vuv_frequency_bands_count]

`K_hat`, the number of voicing frequency bands (Eq. 34): `ceil(L_hat / 3)` for `L_hat <= 36`, else 12. The voicing decisions, amplitude estimation and bit allocation all use it.

| Argument | Type | Meaning |
|---|---|---|
| `l_hat` | `u32` | Harmonic count |

**Returns:** `u32`, 1 to 12 for `L_hat >= 1` (0 for `L_hat = 0`).
**Errors:** none.
**Special concerns:** pure.
**Signature:** `pub fn frequency_bands_count(l_hat: u32) -> u32`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_vuv_amplitude.rs`; `fixed_tia_102_baba_vuv_determine_voicing`.

### `SyntheticSpectrum::at` (float) [@ANCHOR: ham_digital_modes:float_tia_102_baba_pitch_refinement_SyntheticSpectrum_at]

Returns the synthetic spectrum `S_w(m, omega0)` at bin `m` for the float refiner: it finds the harmonic `l` whose band `[ceil(a_l), ceil(b_l))` contains `m` and returns that harmonic's complex amplitude (computed on first use and cached) scaled by the window DFT `W_R` at the bin's offset from the harmonic. A bin in no band gives zero.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `i32` | DFT bin |

**Returns:** `Complex`.
**Errors:** none.
**Special concerns:** `pub(crate)`; needs `&mut self` for the amplitude cache.
**Signature:** `pub(crate) fn at(&mut self, m: i32) -> Complex`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_pitch_refinement.rs`; `fixed_tia_102_baba_pitch_refinement_spectrum_error_and_energy`.

### `window_dft_16384_direct` (float) [@ANCHOR: ham_digital_modes:float_tia_102_baba_pitch_refinement_window_dft_16384_direct]

Computes `W_R(m)` (Eq. 30) directly: the 16384-point DFT of the refinement window as a sum over its 221 nonzero samples (`n = -110..=110`) of `w_R(n) cos(2 pi m n / 16384)` (only the cosine term, since the window is real and even). The cached `window_dft_16384` tabulates `m = 0..=8192` once from this, and falls back to it for other `m`.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `i32` | Bin index |

**Returns:** `f64`.
**Errors:** none.
**Special concerns:** private; 221 cosines per call, which is why the table exists.
**Signature:** `fn window_dft_16384_direct(m: i32) -> f64`
**See also:** test in `tests/integration/ambe_fixed_tia_102_baba_pitch_refinement.rs`; `fixed_tia_102_baba_pitch_refinement_window_dft_16384_q22`.

### `synthesize_repeated_frame_scaled` (fixed TIA-102) [@ANCHOR: ham_digital_modes:fixed_tia_102_baba_synthesis_SynthesisState_synthesize_repeated_frame_scaled]

Repeats the previous frame with every final amplitude multiplied by `scale_q16` (a fade), through `synthesize_core`. The stored last-frame parameters stay untouched, so cumulative fading is applied to the original amplitudes each time. The concealment policy uses it for the faded repeat.

| Argument | Type | Meaning |
|---|---|---|
| `scale_q16` | `i32` | Fade factor, Q16.16 (0 gives silence amplitudes) |

**Returns:** `Option<[i64; N]>`; `None` before any real frame has run.
**Errors:** none raised.
**Special concerns:** advances the noise window and synthesis history like any frame.
**Signature:** `pub fn synthesize_repeated_frame_scaled(&mut self, scale_q16: i32) -> Option<[i64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_general_concealment_Concealer_decide`.

### `synthesize_repeated_frame_scaled` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_synthesis_SynthesisState_synthesize_repeated_frame_scaled]

The float twin: a repeated frame with every amplitude multiplied by `scale` (a fade), leaving the stored last frame untouched so the caller's cumulative fade is applied to the original amplitudes each time.

| Argument | Type | Meaning |
|---|---|---|
| `scale` | `f64` | Fade factor |

**Returns:** `Option<[f64; N]>`; `None` before any real frame has run.
**Errors:** none raised.
**Special concerns:** advances the synthesis state.
**Signature:** `pub fn synthesize_repeated_frame_scaled(&mut self, scale: f64) -> Option<[f64; N]>`
**See also:** test in `tests/integration/ambe_error_policy.rs`; `fixed_tia_102_baba_synthesis_SynthesisState_synthesize_repeated_frame_scaled`.

## Codec2 fixed-point internals anchored in slice 9 (LPC, envelope phase, overlap-add, LSP table) and the timing autocorrelation profile

Integer internals of the Codec2 3200 and 1600 paths plus the baud-rate autocorrelation profile of the timing characterizer. All are pure functions or state updates in memory: no I/O, no locks, no transmitter
keying, so no PTT, band or transmit-gate logic applies.

## Codec2 fixed-point internals anchored in slice 9 (LPC, envelope phase, overlap-add, LSP table) and the timing autocorrelation profile

### `autocorrelation_profile` [@ANCHOR: ham_digital_modes:timing_characterizer_autocorrelation_profile]

The signed autocorrelation of a feature's first difference at every lag corresponding to a baud rate in `[min_baud, max_baud]`. Each lag gives `(baud = rate / lag, mean of d[i] * d[i + lag])`, ordered from the highest baud (shortest lag) to the lowest.
It is the base of `dominant_symbol_period`. A feature that flips every symbol shows a negative trough at the symbol rate and a positive peak at two symbols, so the sign is evidence of the mechanism, not only the magnitude.

| Argument | Type | Meaning |
|---|---|---|
| `feature` | `&[f64]` | Scalar time series, for example a mark/space ratio |
| `feature_rate_hz` | `f64` | Sample rate of `feature`, positive |
| `min_baud`, `max_baud` | `f64` | Baud range, `0 < min_baud < max_baud` |

**Returns:** `Option<Vec<(f64, f64)>>` of `(baud, signed score)`.
**Errors:** `None` when the rate or baud range is non-positive or empty, `feature` has fewer than 4 samples, or the lag range does not fit inside the differenced series.
**Special concerns:** pure; allocates; O(lags x length).
**Signature:** `pub fn autocorrelation_profile(feature: &[f64], feature_rate_hz: f64, min_baud: f64, max_baud: f64) -> Option<Vec<(f64, f64)>>`
**See also:** test `probe_dominant_symbol_period_separates_rtty_cw_and_noise`; `dominant_symbol_period`.

## Float AMBE+2 tone level and unenhanced synthesis anchored in slice 10

### `amplitude_field` [@ANCHOR: ham_digital_modes:float_ambe_plus_2_encoder_amplitude_field]

Maps a tone's per-tone amplitude to the 12-bit level field a chip encoder writes in a tone frame, by interpolating in log2(amplitude) between seven measured 1 kHz-sine points (250, 500, 1000, 2000, 4000, 8000, 16000 give
0x715, 0x725, 0xea2, 0xed2, 0xf12, 0xf62, 0xfa2). Each point is hit exactly, amplitudes outside the range clamp to the end values, and the mapping never decreases. The chip's decoder and this crate's synthesis ignore the field, so no finer fit is possible or planned.

| Argument | Type | Meaning |
|---|---|---|
| `amplitude` | `f64` | Per-tone amplitude (values below 1 are treated as 1) |

**Returns:** `u16`, the level field (0x715 to 0xfa2).
**Errors:** none.
**Special concerns:** private; pure. Used by the float AMBE+2 `next_frame` when a tone is detected.
**Signature:** `fn amplitude_field(amplitude: f64) -> u16`
**See also:** test in `src/ambe/float/ambe_plus_2/encoder.rs`; `fixed_ambe_plus_2_encoder_Encoder_next_frame`.

### `SynthesisState::synthesize_frame_unenhanced` (float TIA-102) [@ANCHOR: ham_digital_modes:float_tia_102_baba_synthesis_SynthesisState_synthesize_frame_unenhanced]

Synthesizes a frame from already-final parameters, skipping spectral enhancement, V/UV smoothing and amplitude smoothing entirely (`amplitudes` and `voiced` go straight to Eq. 127 to 142). It exists for experiments comparing a mode's output with the real chip with those
stages disabled. It records its parameters as the last final amplitudes, so a following repeated frame reuses them exactly, and it is deterministic.

| Argument | Type | Meaning |
|---|---|---|
| `amplitudes` | `&[f64]` | Final amplitudes per harmonic |
| `omega0_tilde` | `f64` | Fundamental, radians per sample |
| `voiced` | `&[bool]` | Voicing per harmonic |

**Returns:** `Option<[f64; N]>`; `None` when the slices differ in length.
**Errors:** none raised.
**Special concerns:** mutates the synthesis state; an experiment hook, not used by the normal decoder path.
**Signature:** `pub fn synthesize_frame_unenhanced(&mut self, amplitudes: &[f64], omega0_tilde: f64, voiced: &[bool]) -> Option<[f64; N]>`
**See also:** test in `src/ambe/float/tia_102_baba/synthesis.rs`; `synthesize_repeated_frame_scaled`.

## Codec2 1600 test-side reference helpers anchored in slice 11

These three live inside the `#[cfg(all(test, feature = "std"))]` block of `src/codec2_1600/mod.rs`; they are reference helpers for the tests, not part of the shipped decoder or encoder.

## Codec2 3200 synthesis (float and fixed)

Each decoded 10 ms sub-frame of a Codec2 3200 model goes through the same pipeline: sample the LPC filter's phase response, set harmonic phases, apply the postfilter, inverse-transform, overlap-add, limit the level. The float path (`SynthesisState`, behind the `std` feature) and the
fixed path (`SynthesisStateFixed`, integer Q23) must agree. They are in-memory computations (no I/O, locks or transmitter keying), so no PTT, band or transmit-gate logic applies.

## Codec2 3200 spectral bridge

The spectral bridge synthesizes a higher-sample-rate (twice the 8 kHz rate) frame from an already-decoded 8 kHz model, without changing the base decode. It is an in-memory computation: no I/O, locks or transmitter keying.

