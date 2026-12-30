
# ham_digital_modes

Amateur-radio digital-mode encoders and decoders as a library crate (AGPL-3.0-or-later; the Codec2 port is the separate LGPL-2.1-only crate `ham_codec2`, and PSK31 the separate LGPL-3.0-or-later crate `ham_psk31`, both re-exported): PSK31 (phase-shift keying at 31 baud, a keyboard digital mode), RTTY (radio teletype), FT8 (a weak-signal digital mode), WSPR (digital amateur-radio modes), the D-STAR header,
Codec2 1600/3200 voice frames, and the AMBE voice codec family (D-STAR, P25 and, behind the `ambe_plus_2` feature, AMBE+2 half-rate).
The hams_local_relay daemon depends on it as a pinned git dependency. `--no-default-features` builds only the fixed-point Codec2 3200
path as `no_std` (see `docs/CODEC2_NO_STD.md`); everything else needs the default `std` feature. `cargo test` runs the unit and
integration tests; `cargo test --features ambe_plus_2` also builds the gated half-rate code.

This README holds the plumbing documentation: the internal DSP (digital signal processing) steps, tables and arithmetic helpers that no operator ever calls
directly, each cited by its semantic anchor (ADR 0090). What an operator gets from each mode (encode a message to audio or bits, decode
audio to text, the frame layouts) is in the user-visible stories under `docs/stories/`:

- `rtty_text_to_audio_and_back.md`, `ft8_message_codec.md`, `wspr_transmit_and_receive.md`,
  `dstar_header_framing.md`, `signal_timing_characterizer.md`
- `ambe_internals.md`, and in `daemons/ham_codec2/docs/stories/`: `codec2_voice_frames.md`, `codec2_3200_internals.md`
- `ambe_p25_voice_frame_wire_path.md`, `ambe_dstar_and_half_rate_frame_layout.md`, `ambe_pitch_refinement.md`

# Internals

## RTTY framing and synthesis internals

Both helpers are private to `src/rtty.rs`. RTTY here is 45.45 baud, 5-bit Baudot, with a 170 Hz shift (`RTTY_BAUD`, `RTTY_DEFAULT_SHIFT_HZ`) and a stop bit of 1.5 bit periods (`RTTY_STOP_BIT_UNITS`). They are pure and have no locks, I/O or hardware side effects; the produced audio is returned to the caller, which decides whether anything is ever transmitted.

## RTTY framing and synthesis internals

### `push_framed_char` [@ANCHOR: push_framed_char]

Appends one character's seven bit periods to a bit vector: a SPACE start bit, the five data bits least significant first (true is MARK),
and a MARK stop bit. The stop bit is one entry here; the audio stage (`framed_bits_to_audio`) stretches it to 1.5 bit periods. It is
called by `text_to_framed_bits` for every character and for every inserted LTRS/FIGS shift code, and directly by tests that build
bit sequences the text path would never produce.

| Argument | Type | Meaning |
|---|---|---|
| `bits` | `&mut Vec<bool>` | The output being built; seven entries are pushed. `true` is MARK, `false` is SPACE. |
| `code` | `u8` | The 5-bit Baudot code; only the low five bits are used. |

**Returns:** Nothing; the vector grows by exactly 7 entries.

**Errors:** None.

**Special concerns:** No I/O, no locking. The "every seventh entry is a stop bit" assumption in `framed_bits_to_audio` relies on this function always pushing exactly 7 bits.

**Signature:** `fn push_framed_char(bits: &mut Vec<bool>, code: u8)`

**See also:** `text_to_framed_bits`, `framed_bits_to_audio`; test `round_trips_a_real_cq_call_through_letters_and_figures_shifts`.

### `framed_bits_to_audio` [@ANCHOR: framed_bits_to_audio]

The FSK (frequency-shift keying) synthesis behind `rtty_modulate`, kept separate so tests can feed it bit sequences that the text path
would never produce (for example a figures run with no unshift code, to exercise unshift-on-space). MARK is `mark_hz` and SPACE is
`mark_hz + 170`. The phase accumulator runs across all bits so the waveform is continuous (no splatter from phase jumps), and each bit
lasts `sample_rate / 45.45` samples, rounded per bit. Every seventh bit (index modulo 7 equal to 6) is taken to be a stop bit and is
lengthened to 1.5 times, so it assumes the input is built from 7-bit frames.

| Argument | Type | Meaning |
|---|---|---|
| `bits` | `&[bool]` | One entry per bit period, `true` MARK, `false` SPACE; length should be a multiple of 7. |
| `mark_hz` | `f64` | MARK tone frequency in Hz (the default in this module is 2125 Hz). |
| `sample_rate` | `u32` | Output sample rate in Hz. |

**Returns:** `Vec<i16>` of mono PCM (pulse-code modulation) at 0.9 of full scale. Empty input gives an empty vector.

**Errors:** None; it does not validate the frame structure.

**Special concerns:** Allocates the whole output; cost is linear in the output length; no I/O. This function only makes samples. Whoever sends them to a radio owns the transmit gate and band check; nothing in this crate keys a transmitter.

**Signature:** `fn framed_bits_to_audio(bits: &[bool], mark_hz: f64, sample_rate: u32) -> Vec<i16>`

**See also:** tests `unshift_on_space_recovers_a_letter_after_an_unsent_shift_code` and `implausible_figs_run_pre_emptively_unshifts_without_a_space` in `src/rtty.rs`; `rtty_modulate`.

## RTTY correlators

The decoder decides every bit by correlating a window of audio against the MARK and SPACE tones and comparing the energies. These items are private to `src/rtty.rs`.

## RTTY correlators

### `window_mark_space_energy` [@ANCHOR: window_mark_space_energy]

The slow reference correlator. For one window it computes the quadrature (I and Q) correlation against the MARK and SPACE tones,
recomputing sine and cosine for every sample, and returns whether MARK is stronger together with both energies (I squared plus Q
squared). It is not used on the decode path; the tests compare it with the table-driven version so the two paths cross-check each
other.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | The window; phase counts from its first sample. |
| `mark_hz`, `space_hz` | `f64` | The two tone frequencies in Hz. |
| `sample_rate` | `u32` | Sample rate in Hz. |

**Returns:** `(mark_stronger, mark_energy, space_energy)`; energies are in normalised linear units (samples divided by `i16::MAX`).

**Errors:** None; an empty window gives `(false, 0.0, 0.0)`.

**Special concerns:** Pure; cost is one `cos` and `sin` pair per tone per sample, which is why `TrigTables` exists.

**Signature:** `fn window_mark_space_energy(samples: &[i16], mark_hz: f64, space_hz: f64, sample_rate: u32) -> (bool, f64, f64)`

**See also:** `TrigTables::window_evidence`; test `mark_space_ratio_separates_signal_from_noise_across_a_full_amplitude_sweep`.

### `TrigTables::window_evidence` [@ANCHOR: TrigTables::window_evidence]

Correlates `samples[start..start+len]` against the tables and returns the signed MARK-to-SPACE ratio in dB (positive means MARK is
stronger; energies are floored at 1e-15 so the logarithm is finite) together with the linear total MARK plus SPACE energy. The ratio
drives every bit decision; the energy is what the frequency search compares across candidates, because a dB value saturates and a
linear energy tracks the correlator's real frequency-mismatch rolloff. A window short by up to 10 percent, and one longer than the
tables, is shortened to what is available; this lets the last character of a whole-buffer decode through.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | The audio buffer. |
| `start` | `usize` | First sample of the window. |
| `len` | `usize` | Wanted window length in samples. |

**Returns:** `Some((ratio_db, total_energy))`, or `None` when `len` is zero, `start` is past the end, or more than 10 percent of the window is missing.

**Errors:** None beyond the `None` cases. A heavily shortened window would give an unreliable ratio, which is why it is refused.

**Special concerns:** Pure and non-blocking; read-only access to the tables.

**Signature:** `fn window_evidence(&self, samples: &[i16], start: usize, len: usize) -> Option<(f64, f64)>`

**See also:** `TrigTables::signed_ratio_db`, `frame_score`; test `round_trips_a_real_cq_call_through_letters_and_figures_shifts`.

### `TrigTables::signed_ratio_db` [@ANCHOR: TrigTables::signed_ratio_db]

`window_evidence` with the energy dropped, for the many callers that need only the MARK-to-SPACE ratio: the persistence check, the
data-bit decisions in `attempt_character` and `characterize_rtty_signature`. It has the same window rules, so it returns `None` for
exactly the same inputs.

| Argument | Type | Meaning |
|---|---|---|
| `samples`, `start`, `len` | `&[i16]`, `usize`, `usize` | As for `window_evidence`. |

**Returns:** `Some(ratio_db)` (positive = MARK stronger), or `None` as described there.

**Errors:** None.

**Special concerns:** Pure; no side effects.

**Signature:** `fn signed_ratio_db(&self, samples: &[i16], start: usize, len: usize) -> Option<f64>`

**See also:** `TrigTables::window_evidence`; test `round_trips_a_real_cq_call_through_letters_and_figures_shifts`.

### `TrigBank::new_with_offsets` [@ANCHOR: TrigBank::new_with_offsets]

Builds one `TrigTables` per carrier offset in the given list, each with MARK at the configured frequency plus that offset and SPACE
170 Hz above it. It keeps the offset list so a decoder can report the real offset of the table that won; indexing a one-table bank
into the nine-entry default list would otherwise report the wrong value (-40 Hz instead of 0 Hz). A decoder that scans many channels
passes the single-entry list `FIXED_OFFSET_HZ` (0 Hz) so each decoder does no inner frequency search.

| Argument | Type | Meaning |
|---|---|---|
| `offsets` | `&'static [f64]` | Offsets in Hz relative to `mark_hz`. |
| `mark_hz` | `f64` | Nominal MARK frequency in Hz. |
| `sample_rate` | `u32` | Sample rate in Hz. |
| `capacity` | `usize` | Table length per offset, in samples. |

**Returns:** A `TrigBank` with `tables` (one per offset, same order) and `offsets`.

**Errors:** None. Memory scales with offsets times capacity.

**Special concerns:** Built once and then read-only. No I/O.

**Signature:** `fn new_with_offsets(offsets: &'static [f64], mark_hz: f64, sample_rate: u32, capacity: usize) -> Self`

**See also:** `TrigBank::new`, `RttyDecoder::new_fixed`; test `fixed_decoder_char_yield_vs_mismatch`.

## RTTY edge detection and scan

These private functions in `src/rtty.rs` find character start edges by scoring a whole seven-bit frame, so noise and partial matches are rejected.
All are pure functions of the audio and the tables except `rtty_scan`, which advances a `ScanState`.

## RTTY edge detection and scan

### `pre_is_persistently_mark` [@ANCHOR: pre_is_persistently_mark]

Checks that the bit period just before a candidate start edge is steady MARK: it splits that period into `PERSIST_SUBWINDOWS` (2)
sub-windows and requires each to read more than `PERSIST_RATIO_THRESHOLD_DB` (4 dB) toward MARK. This rejects candidates whose
context is not an idle or previous stop bit, because noise rarely sustains MARK across several independent windows. Where less than
one bit of history exists, only the whole sub-windows that fit are checked; an edge within one sub-window of the buffer start passes
without a test.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | The buffered audio. |
| `edge_pos` | `usize` | Candidate start-bit edge, in samples. |
| `geo` | `&FrameGeometry` | Bit and window lengths for the sample rate. |
| `trig` | `&TrigTables` | The tables for the frequency hypothesis being tested. |

**Returns:** `true` when every checked sub-window is MARK-ward, `false` otherwise (including when a window cannot be evaluated).

**Errors:** None.

**Special concerns:** Pure. It exists to stop the position refinement sliding a first character whose first data bit equals its start bit late by up to half a bit.

**Signature:** `fn pre_is_persistently_mark(samples: &[i16], edge_pos: usize, geo: &FrameGeometry, trig: &TrigTables) -> bool`

**See also:** `frame_score`; test `round_trips_a_real_cq_call_through_letters_and_figures_shifts`.

### `frame_score` [@ANCHOR: frame_score]

Rates a candidate start edge using the whole 7-bit frame, after the persistence check. It correlates the start-bit window, the five
data-bit windows and the 1.5-bit stop window, each from the table passed in. It returns three numbers in a `FrameEvidence`: an
`accept_score`, the sum of the start (SPACE-ward), stop (MARK-ward) and five data-bit ratios, each clipped to `PER_WINDOW_CLIP_DB`
(18 dB), which decides whether a character is there; a `raw_score`, the unclipped start-plus-stop ratio, used to find the exact edge
position because clipping flattens a strong peak; and `magnitude`, the total linear energy, used to choose between frequency
candidates. The scores are ratios, so the same thresholds work across amplitudes.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | The buffered audio. |
| `edge_pos` | `usize` | Candidate start-bit edge, in samples. |
| `geo` | `&FrameGeometry` | Window lengths. |
| `trig` | `&TrigTables` | Tables for one frequency hypothesis. |

**Returns:** `Some(FrameEvidence { accept_score, raw_score, magnitude })`, or `None` if the persistence check fails or any window runs past the buffered audio.

**Errors:** None. A streaming caller must distinguish "not enough audio yet" from "not a character"; `rtty_scan` does this with its lookahead check.

**Special concerns:** Pure, seven window correlations per call; it is the hot path of the decoder.

**Signature:** `fn frame_score(samples: &[i16], edge_pos: usize, geo: &FrameGeometry, trig: &TrigTables) -> Option<FrameEvidence>`

**See also:** `pre_is_persistently_mark`, `best_frame_evidence`, `rtty_scan`; test `round_trips_a_real_cq_call_through_letters_and_figures_shifts`.

### `best_frame_evidence` [@ANCHOR: best_frame_evidence]

Evaluates `frame_score` at one position for every table in the bank and keeps only candidates whose `accept_score` is above
`FRAME_SCORE_THRESHOLD_DB` (80 dB). Of those it returns the one with the greatest linear `magnitude`, with its table index. Energy
chooses the winner because the clipped score saturates and cannot tell neighbouring offsets apart, and a sum of dB ratios was
measured to be the wrong physical quantity; the clipped score only gates noise. This is the automatic frequency control (AFC) search,
run at every scan position so a drifted station is reacquired.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | Buffered audio. |
| `edge_pos` | `usize` | Candidate edge position. |
| `geo` | `&FrameGeometry` | Window lengths. |
| `bank` | `&TrigBank` | The frequency hypotheses. |

**Returns:** `Some((table_index, FrameEvidence))` for the winner, or `None` when no table clears the threshold.

**Errors:** None.

**Special concerns:** Pure; cost is the bank size (9 by default) times one `frame_score`.

**Signature:** `fn best_frame_evidence(samples: &[i16], edge_pos: usize, geo: &FrameGeometry, bank: &TrigBank) -> Option<(usize, FrameEvidence)>`

**See also:** `rtty_scan`; test `rtty_decoder_tracks_a_real_off_air_frequency_offset`.

### `rtty_scan` [@ANCHOR: rtty_scan]

The loop shared by the whole-buffer decoder (`rtty_demodulate`) and the streaming decoder (`RttyDecoder::feed`). It steps through the
buffer in steps of one eighth of a bit period (`SCAN_GRID_PER_BIT`). At each position `best_frame_evidence` is tried against the full
offset bank. When it finds a candidate, the table is fixed for that character, and the position is refined over plus or minus half a
bit by taking the highest raw score. `attempt_character` then makes the hard decision, and on success the decoder emits the text,
records the winning offset and jumps past the character. A failed attempt just moves on one step. In streaming mode it stops,
leaving the position unchanged, when the character plus the refinement margin is not fully buffered yet, so the next call retries
the same position and no character is lost across a chunk boundary.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | The audio buffer; positions in `state` index into it. |
| `geo` | `&FrameGeometry` | Bit and window lengths for the sample rate. |
| `bank` | `&TrigBank` | Frequency hypotheses. |
| `state` | `&mut ScanState` | Resume position, shift state and locked offset; updated in place. |
| `stop_if_insufficient_lookahead` | `bool` | `false` for whole-buffer decoding, `true` for streaming. |

**Returns:** The newly decoded characters as a `String` (empty when none).

**Errors:** None. A zero-length bit window (a sample rate too low for one sample per bit) returns an empty string.

**Special concerns:** Pure apart from mutating `state`; no I/O or locks. Cost per position is one bank search. It decodes only; it never transmits.

**Signature:** `fn rtty_scan(samples: &[i16], geo: &FrameGeometry, bank: &TrigBank, state: &mut ScanState, stop_if_insufficient_lookahead: bool) -> String`

**See also:** `attempt_character`, `RttyDecoder::feed`; tests `round_trips_a_real_cq_call_through_letters_and_figures_shifts`, `rtty_decoder_tracks_a_real_off_air_frequency_offset`.

## RTTY presence signature

### `characterize_rtty_signature` [@ANCHOR: characterize_rtty_signature]

A cheap, decode-free probe that is not wired into any decoder. It cuts the audio into whole one-bit-period hops and takes the sign of
the MARK/SPACE ratio of each, and reports the fraction of adjacent hops that differ and a histogram of run lengths (runs of 8 hops or
more share the last bucket). Measurement showed that keyed RTTY and noise both flip about half the time, so the one case it separates
cleanly is a steady unkeyed carrier, which never flips. It is kept, with that negative result, so nobody re-derives it.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[i16]` | Audio to examine. |
| `candidate_hz` | `f64` | MARK frequency to test; SPACE is 170 Hz above. |
| `sample_rate` | `u32` | Sample rate in Hz. |

**Returns:** `Some(RttySignature { sign_flip_rate: f64 in [0, 1], run_length_histogram: [usize; 8] })`, or `None` with fewer than two hops or when the sample rate is too low for one sample per bit.

**Errors:** None beyond `None`.

**Special concerns:** Pure; allocates one sign per hop. Not called by `RttyDecoder`, `rtty_scan` or any pipeline, so it affects no decode.

**Signature:** `fn characterize_rtty_signature(samples: &[i16], candidate_hz: f64, sample_rate: u32) -> Option<RttySignature>`

**See also:** test `rtty_signature_reports_flip_rate_run_lengths_and_degenerate_inputs`.

## FT8 waveform internals

### `gfsk_pulse` [@ANCHOR: gfsk_pulse]

The Gaussian-smoothed frequency pulse for one FT8 symbol, with a bandwidth-time product of 2.0 (`FT8_BT`): half the difference of two
error functions, `(erf(k*BT*(t+0.5)) - erf(k*BT*(t-0.5))) / (2T)`, where t is in symbol periods, T is the symbol period in seconds and
k is pi times the square root of 2 over ln 2, computed directly rather than as a literal. It integrates to 1 over time, so a symbol's
frequency offset adds up to the tone number. `synthesize_waveform` passes it to `synthesize_waveform_with_pulse`, which integrates the
deviation into phase.

| Argument | Type | Meaning |
|---|---|---|
| `t_over_symbol_period` | `f64` | Time relative to the symbol centre, in symbol periods. |
| `symbol_period_s` | `f64` | Symbol period in seconds (0.16 s for FT8). |

**Returns:** The pulse value in 1/seconds (the area-normalised deviation).

**Errors:** None; uses `libm::erf`, so it works in the same builds as the rest of the module.

**Special concerns:** Pure and cheap. Smoothing the tone steps confines the spectrum; the waveform it shapes is what goes to the radio, and the caller of `synthesize_waveform` owns the transmit gate.

**Signature:** `fn gfsk_pulse(t_over_symbol_period: f64, symbol_period_s: f64) -> f64`

**See also:** test `gfsk_pulse_shaping_suppresses_out_of_band_energy_more_than_an_unfiltered_pulse` in `src/ft8.rs`.

## WSPR encode internals (`wspr.rs`)

### `callsign_char_code` [@ANCHOR: callsign_char_code]

Maps one byte of a callsign to the 6-bit-ish code the WSPR callsign packer uses: a digit to 0-9, a space to 36 and a capital letter to 10-35 (`A` is 10). Anything else, including lower case, has no code. `pack_call` calls it for each of the six positions of the padded callsign and fails the whole pack if any position has none, so callers upper-case the callsign first.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `u8` | One byte (ASCII character) of the padded six-character callsign. |

**Returns:** `Option<u8>`: `Some(code)` in 0..=36, `None` for an unmappable byte. **Errors:** none; `None` is the failure signal. **Special concerns:** private and pure. No I/O, no locks, no transmit side effects (a pure function). It is deliberately a different table from `grid_char_code` (letters start at 10 here and at 0 there).

**Location:** `src/wspr.rs`. **Signature:** `fn callsign_char_code(c: u8) -> Option<u8>`. **See also:** `grid_char_code`; test `sync_vector_has_the_documented_symbol_count` (`wspr.rs`).

### `grid_char_code` [@ANCHOR: grid_char_code]

Maps one byte of a Maidenhead grid locator to the code the WSPR grid packer needs: a digit to 0-9, a space to 36 and a capital letter to 0-25 (`A` is 0, not 10, which is what the Maidenhead base-18 and base-10 arithmetic in the grid packer wants). Anything else, including lower case, has no code. `pack_grid4_power` calls it for the four characters of the locator.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `u8` | One byte of the locator. |

**Returns:** `Option<u8>`: `Some(code)`, `None` for an unmappable byte. **Errors:** none; `None` is the failure signal. **Special concerns:** private and pure. No I/O, no locks, no transmit side effects (a pure function). Not interchangeable with `callsign_char_code`.

**Location:** `src/wspr.rs`. **Signature:** `fn grid_char_code(c: u8) -> Option<u8>`. **See also:** `callsign_char_code`; test `sync_vector_has_the_documented_symbol_count` (`wspr.rs`).

[@ANCHOR: interleave_permutation] produces the interleaver's order: it runs the integers 0..255 through an 8-bit bit
reversal and keeps, in order, the results below 162. Coded bit `p` is sent in symbol position `perm[p]`, so the
result is a bijection on 0..161 (tested), and the decoder undoes it by reading position `perm[p]` for bit `p`.

[@ANCHOR: convolutional_encode] is the rate-1/2, constraint-length-32 encoder. For each of the 88 input bits, taken
most significant bit first from the 11 bytes, it shifts the bit into a 32-bit register and emits the parity of the
register ANDed with `POLY1` (`0xF2D05351`) and then with `POLY2` (`0xE4613C47`). The input holds 50 payload bits and
38 zero bits (6 to the byte boundary and 32 to flush the register), giving 176 coded bits of which only the first 162
are transmitted.

[@ANCHOR: wrap_mono_i16_as_wav] writes the WAV (a common audio file format) container used by the test fixtures: `RIFF` with length
`36 + data`, `WAVE`, a 16-byte PCM `fmt ` chunk (mono, the given sample rate, byte rate twice the sample rate, block
align 2, 16 bits) and a `data` chunk with the samples in little-endian order, so `data` always starts at byte 36 and
the samples at byte 44.

The noise generator for the fixtures is a SplitMix64 pseudo-random generator, deterministic for a given seed and not for cryptographic use:

### `SplitMix64::next_u64` [@ANCHOR: SplitMix64::next_u64]

Advances the test-fixture noise generator by one step and returns 64 pseudo-random bits. The generator is SplitMix64: it adds the golden-ratio constant `0x9E3779B97F4A7C15` to its state (wrapping) and scrambles the result with two xor-shift-multiply rounds (shifts 30 and 27, multipliers `0xBF58476D1CE4E5B9` and `0x94D049BB133111EB`) and a final xor-shift by 31. It is deterministic for a given seed and is not for cryptographic use; it exists so the WSPR WAV fixtures are reproducible.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut SplitMix64` | The generator; its one `u64` of state is mutated. |

**Returns:** `u64`, 64 bits of output. **Errors:** none (wrapping arithmetic never panics). **Special concerns:** private to the fixture noise generator (`add_awgn`), not thread-safe by itself (`&mut self`; one generator per caller). No I/O, no locks. Never use it for anything secret.

**Location:** `src/wspr.rs`. **Signature:** `fn next_u64(&mut self) -> u64`. **See also:** `SplitMix64::next_gaussian`; test `wav_fixture_returns_none_for_the_same_out_of_scope_messages_as_the_underlying_encoder` (`wspr.rs`).

### `SplitMix64::next_gaussian` [@ANCHOR: SplitMix64::next_gaussian]

Draws one standard-normal (mean 0, standard deviation 1) sample for the fixture noise: two uniform numbers in (0, 1] (from `next_open01`, which never returns 0 so the logarithm is finite) go through the Box-Muller transform, keeping only the cosine branch, `sqrt(-2 ln u1) * cos(2 pi u2)`. The fixture scales it by the requested noise standard deviation and adds it to the samples.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut SplitMix64` | The generator; advanced by two `next_u64` steps. |

**Returns:** `f64`, a normally distributed sample. **Errors:** none. **Special concerns:** private, deterministic for a given seed, not cryptographic. No I/O, no locks, no transmit side effects (a pure function).

**Location:** `src/wspr.rs`. **Signature:** `fn next_gaussian(&mut self) -> f64`. **See also:** `SplitMix64::next_u64`; test `wav_fixture_returns_none_for_the_same_out_of_scope_messages_as_the_underlying_encoder` (`wspr.rs`).

## WSPR sequential decode internals (`wspr_decode.rs`)

[@ANCHOR: fano_bit_metric] is the branch metric of sequential decoding for one coded bit: `log2(P(r|hyp) / P(r)) - R`
with `R = 0.5` bits per coded bit for a rate-1/2 code, where the received value `r` is modelled as the bipolar
amplitude (+ for 1, - for 0) plus Gaussian noise of the given standard deviation, and `P(r)` averages the two
hypotheses. It subtracts the larger of the two Gaussian exponents before exponentiating so that a received value far
from both hypotheses gives a finite metric instead of `0/0`; the normalising constant cancels and is left out. A
correct path therefore gains metric and a wrong one loses it.

[@ANCHOR: deinterleave_symbol_values] converts values indexed by transmitted symbol position into values indexed by
coded-bit position, `out[p] = in[perm[p]]`, using the same permutation function as the encoder so it is the exact
inverse. The decoder is given the data-bit soft value of each symbol, never the sync bit.

## WSPR sync search internals (`wspr_sync.rs`)

### `samples_per_symbol` [@ANCHOR: samples_per_symbol]

Computes how many audio samples make up one WSPR symbol at a given sample rate: `sample_rate / (12000 / 8192)`, rounded, so 8192 at 12 kHz. The same number is the FFT (fast Fourier transform) length of the sync search, because WSPR's tone spacing equals its symbol rate, so every FFT bin is exactly one tone wide. A zero sample rate gives 0, which callers refuse before planning an FFT.

| Argument | Type | Meaning |
|---|---|---|
| `sample_rate` | `u32` | Audio sample rate in hertz. |

**Returns:** `usize`, samples per symbol (8192 at 12000 Hz). **Errors:** none; the callers (`find_sync` and its helpers) reject a zero result before using it as a length. **Special concerns:** private and pure. No I/O, no locks, no transmit side effects (a pure function).

**Location:** `src/wspr_sync.rs`. **Signature:** `fn samples_per_symbol(sample_rate: u32) -> usize`. **See also:** `spectrum_matrix`, `block_spectrum`; test `sample_rate_zero_returns_none_instead_of_reaching_a_zero_length_fft` (`wspr_sync.rs`).

[@ANCHOR: spectrum_matrix] builds the 162-row table of magnitudes for a start position: row `s` is the spectrum of
the block starting at `start + s * samples_per_symbol`, restricted to bins `bin_lo..=bin_hi_inclusive` and
shifted down by a sub-bin frequency offset first. It returns nothing, rather than panicking, when the window runs
past the end of the audio or the bin range is empty or beyond the FFT length. The per-row work is
[@ANCHOR: block_spectrum]: multiply the block by `exp(-j 2 pi offset n / sample_rate)` (phase restarting at zero
for each block, so the result depends only on the block position and offset, which lets `find_sync` cache blocks),
take the FFT with a plan supplied by the caller, and return the magnitudes of the requested bins.

### `tone_magnitudes_from_matrix` [@ANCHOR: tone_magnitudes_from_matrix]

Cuts four consecutive columns, starting at `base_bin`, out of each of the 162 rows of the spectrum table, giving the magnitudes of tones 0 to 3 for every symbol. The sync search calls it once per candidate frequency to get the evidence that `sync_statistic` and the decoder use.

| Argument | Type | Meaning |
|---|---|---|
| `mat` | `&[Row]` where `Row: AsRef<[f64]>` | The spectrum table from `spectrum_matrix`: one row per symbol, columns are FFT bins from `bin_lo`. |
| `bin_lo` | `usize` | The FFT bin that column 0 of the table represents. |
| `base_bin` | `usize` | FFT bin of tone 0; must be at least `bin_lo` and leave room for four columns. |

**Returns:** `[[f64; 4]; 162]`, the four tone magnitudes of every symbol. **Errors:** none, but it panics (index out of range or underflow of `base_bin - bin_lo`) if `base_bin` is below `bin_lo` or fewer than four columns remain; the callers choose the bin range so this cannot happen. **Special concerns:** private and pure. No I/O, no locks, no transmit side effects (a pure function).

**Location:** `src/wspr_sync.rs`. **Signature:** `fn tone_magnitudes_from_matrix<Row: AsRef<[f64]>>(mat: &[Row], bin_lo: usize, base_bin: usize) -> [[f64; 4]; WSPR_NUM_SYMBOLS]`. **See also:** `spectrum_matrix`; test `expected_decodable_bits` (`wspr_sync.rs`).

The score for a candidate is built from three pieces, each its own entry below.

### `sync_pattern` [@ANCHOR: sync_pattern]

Returns the WSPR sync vector (`SYNC_VECTOR`, 162 bits) as +1.0 for a 1 bit and -1.0 for a 0 bit, which is the reference that the candidate's sync statistic is compared against in `cosine_score`.

| Argument | Type | Meaning |
|---|---|---|
| (none) | | |

**Returns:** `[f64; 162]` of +1.0 and -1.0. **Errors:** none. **Special concerns:** private and pure; the values are constants of the WSPR specification. No I/O, no locks, no transmit side effects (a pure function).

**Location:** `src/wspr_sync.rs`. **Signature:** `fn sync_pattern() -> [f64; WSPR_NUM_SYMBOLS]`. **See also:** `sync_statistic`, `cosine_score`; test `expected_decodable_bits` (`wspr_sync.rs`).

### `sync_statistic` [@ANCHOR: sync_statistic]

Reduces the four tone magnitudes of each symbol to one number that carries the sync bit: `max(tone 1, tone 3) - max(tone 0, tone 2)`. WSPR sends the sync bit in the low bit of the tone number, so with the window correctly aligned the value is positive when the sync bit is 1 and negative when it is 0, whatever the data bit; misaligned or noise-only windows give values with no consistent sign.

| Argument | Type | Meaning |
|---|---|---|
| `tone_mags` | `&[[f64; 4]; 162]` | Magnitudes of tones 0 to 3 for every symbol (from `tone_magnitudes_from_matrix`). |

**Returns:** `[f64; 162]`, the signed statistic per symbol. **Errors:** none. **Special concerns:** private and pure. No I/O, no locks, no transmit side effects (a pure function).

**Location:** `src/wspr_sync.rs`. **Signature:** `fn sync_statistic(tone_mags: &[[f64; 4]; WSPR_NUM_SYMBOLS]) -> [f64; WSPR_NUM_SYMBOLS]`. **See also:** `sync_pattern`, `cosine_score`; test `expected_decodable_bits` (`wspr_sync.rs`).

### `cosine_score` [@ANCHOR: cosine_score]

Scores how well a candidate's sync statistic matches the sync pattern as a cosine similarity, `sum(tt * pattern) / (|tt| * |pattern|)`, in -1..1; an all-zero statistic scores 0. It replaced a mean-absolute-value normalisation, which gave the maximum score whenever all signs merely agreed and so accepted noise; random noise scores at most about 0.29, a real signal much more (see the comment on the minimum acceptable score in `wspr_sync.rs`).

| Argument | Type | Meaning |
|---|---|---|
| `tt` | `&[f64; 162]` | The sync statistic from `sync_statistic`. |
| `pattern` | `&[f64; 162]` | The +1/-1 sync pattern from `sync_pattern` (its norm is taken as the square root of 162). |

**Returns:** `f64` in -1.0..=1.0; 0.0 when `tt` has zero norm. **Errors:** none. **Special concerns:** private and pure. No I/O, no locks, no transmit side effects (a pure function).

**Location:** `src/wspr_sync.rs`. **Signature:** `fn cosine_score(tt: &[f64; WSPR_NUM_SYMBOLS], pattern: &[f64; WSPR_NUM_SYMBOLS]) -> f64`. **See also:** `sync_statistic`, `sync_pattern`; test `expected_decodable_bits` (`wspr_sync.rs`).

[@ANCHOR: extract_all_four_tone_magnitudes] is the shared extraction step: after rejecting a zero sample rate, a
non-finite or negative `base_hz`, or one above half the sample rate, it takes the nearest bin to `base_hz`, applies
the remaining fraction as the sub-bin offset, plans an FFT and returns all four tone magnitudes of the 162 symbols
(or nothing for a short buffer). [@ANCHOR: extract_impossible_tone_evidence] returns the two tones that cannot be
present given the known sync bit (indices `1 - sync` and `3 - sync`), a noise-only reference per symbol.

Two ways to turn evidence into decoder inputs exist. [@ANCHOR: evidence_to_symbol_values_windowed] is the production
one, with the window half-width as a parameter: signed value `v1 - v0`; amplitude the window mean of the larger tone
minus the window mean of the smaller; noise the square root of the summed variances of the two; amplitude and noise
floored at 1e-9. The window is the symbol plus `half_width` neighbours each side, clamped at both ends.
[@ANCHOR: evidence_to_symbol_values_windowed_clean_reference] is the alternative that takes the noise from the
impossible-tone reference instead (population standard deviation of the 2 x window values). It measured worse at low
SNR (signal-to-noise ratio) and is kept only for the diagnostic tests that record that result.

## AMBE (TIA-102.BABA) float codec internals: bit handling, pitch, voicing, quantization and synthesis

These are the internal steps of the float P25 full-rate codec in `src/ambe/float/tia_102_baba/`. The user-visible path through
them (receive, decode, transmit) is told in `docs/stories/ambe_p25_voice_frame_wire_path.md`; this section covers the helpers
and the equations behind each stage, in the order the encoder meets them. Equation numbers refer to TIA-102.BABA_2003.

## AMBE (TIA-102.BABA) float codec internals: bit handling, pitch, voicing, quantization and synthesis

### Bit prioritization helpers

#### `raster_unscan_bits` [@ANCHOR: raster_unscan_bits]

The inverse of the raster scan used by the bit prioritization step: given the flat list of scanned bits and the width in bits of each column, it walks the same order (most significant bit level first, and within a level column by column, skipping columns narrower than the level) and rebuilds the integer value of each column. `deprioritize_bits` calls it to undo the transmit-side ordering that puts the most important bits first.

| Argument | Type | Meaning |
|---|---|---|
| `bits` | `&[bool]` | The scanned bits, in transmit order; borrowed. |
| `widths` | `&[u8]` | Width in bits of each column, one entry per column. |

**Returns:** `Option<Vec<u32>>`: one value per column. **Errors:** `None` when the number of bits does not match the widths exactly: too few bits (the cursor runs off the end) or bits left over. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/bit_prioritization.rs`. **Signature:** `fn raster_unscan_bits(bits: &[bool], widths: &[u8]) -> Option<Vec<u32>>`. **See also:** `read_bits`, `deprioritize_bits`; test `extract_fundamental_frequency_quantizer_is_independent_of_l_hat_and_k_hat` (`ambe/float/tia_102_baba/bit_prioritization.rs`).

#### `read_bits` [@ANCHOR: read_bits]

Reads the next `n` bits of a bit slice, most significant first, as an integer and advances the caller's cursor past them. `deprioritize_bits` calls it once for each fixed-width field of the frame.

| Argument | Type | Meaning |
|---|---|---|
| `bits` | `&[bool]` | The bit slice; borrowed. |
| `idx` | `&mut usize` | Cursor: index of the next unread bit; advanced by `n` on success (partly advanced on failure, so discard it). |
| `n` | `usize` | How many bits to read; at most 32 to fit the result. |

**Returns:** `Option<u32>`: the value, first bit read is the most significant. **Errors:** `None` when fewer than `n` bits remain. **Special concerns:** private; mutates only the cursor passed in. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/bit_prioritization.rs`. **Signature:** `fn read_bits(bits: &[bool], idx: &mut usize, n: usize) -> Option<u32>`. **See also:** `raster_unscan_bits`; test `extract_fundamental_frequency_quantizer_is_independent_of_l_hat_and_k_hat` (`ambe/float/tia_102_baba/bit_prioritization.rs`).

#### `set_bit` [@ANCHOR: set_bit]

Writes one received bit into the de-interleaved code vectors: it sets bit `source.1` (0 is the least significant) of vector `source.0` when the received symbol bit is 1, and does nothing for a 0, because the vectors start as zero. The de-interleaver calls it for each of the frame's bit positions in turn.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `&mut [u32; 8]` | The eight code vectors being rebuilt, mutated in place. |
| `source` | `BitSource` | A `(vector index, bit index)` pair: which vector (0..=7) and which bit of it; must be in range or the call panics. |
| `value` | `bool` | The received bit. |

**Returns:** nothing. **Errors:** panics if `source.0` is 8 or more or `source.1` is 32 or more; the interleave tables only contain valid positions. **Special concerns:** private; mutates only `c`. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/interleave.rs`. **Signature:** `fn set_bit(c: &mut [u32; 8], source: BitSource, value: bool)`. **See also:** `deinterleave_from_dibit_symbols`; test `symbol_0_matches_annex_h_hand_read_values` (`ambe/float/tia_102_baba/interleave.rs`).

### Pitch analysis (section 5.1)

#### `lowpass_filtered_sample` [@ANCHOR: lowpass_filtered_sample]

Computes one sample of the lowpass-filtered copy of the speech that pitch analysis works on (Eq. 9): the sum of 21 input samples around `center + n`, weighted by the symmetric Annex D filter taps (`lowpass_filter_tap(j)` for j from -10 to 10).

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[f64]` | The raw speech buffer; borrowed. |
| `center` | `usize` | Index in `raw` of the analysis frame's centre sample. |
| `n` | `i32` | Offset from the centre of the sample wanted, -150..=150 for the pitch window. |

**Returns:** `f64`, the filtered sample. **Errors:** panics (index out of range) if `raw` does not extend at least 10 samples past both ends of the range asked for; `PitchAnalysisFrame::new` documents the 160-sample margin it needs. **Special concerns:** private and pure; it indexes the buffer directly with no bounds check of its own. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `fn lowpass_filtered_sample(raw: &[f64], center: usize, n: i32) -> f64`. **See also:** `PitchAnalysisFrame::new`; test `periodic_pulse_train` (`ambe/float/tia_102_baba/pitch.rs`).

#### `PitchAnalysisFrame::r` [@ANCHOR: PitchAnalysisFrame::r]

Returns the autocorrelation `r(t)` for a fractional lag by linear interpolation between the two neighbouring table entries (Eq. 8). The table only holds non-negative lags because `r` is an even function; the upper neighbour is clamped to the last entry (lag 151).

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&PitchAnalysisFrame` | The prepared frame. |
| `t` | `f64` | Lag in samples, 0.0 to 151.0. |

**Returns:** `f64`, the interpolated autocorrelation. **Errors:** panics if `t` is negative or `floor(t)` is above 151; `error_function` only passes `n * P` with `n * P` at most 150. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `fn r(&self, t: f64) -> f64`. **See also:** `PitchAnalysisFrame::error_function`; test `periodic_pulse_train` (`ambe/float/tia_102_baba/pitch.rs`).

#### `PitchAnalysisFrame::error_function` [@ANCHOR: PitchAnalysisFrame::error_function]

Evaluates `E(P)` of Eq. 5 for a candidate pitch period `P` in samples: the energy minus `P` times the sum of `r(nP)` over the multiples of `P` that fit in the window, divided by the energy times `1 - P * sum(w^4)`. A small value means a good period. Two deliberate departures are in the code and the comment above it: a value that comes out slightly negative is raised to 0 (the look-ahead ratio tests would otherwise be ill-defined, as in the OP25 reference), and a silent frame (denominator near zero) returns 1.0, the worst error, instead of 0/0. The value is not capped at 1.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&PitchAnalysisFrame` | The prepared frame. |
| `p` | `f64` | Candidate period in samples; the candidate set is 21.0 to 122.0 in steps of 0.5. |

**Returns:** `f64` error, 0.0 or more; 1.0 for silence. **Errors:** none. **Special concerns:** public and pure; called up to 203 times per frame per tracker, each call a short sum. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `pub fn error_function(&self, p: f64) -> f64`. **See also:** `look_back_pitch_tracking`, `look_ahead_pitch_tracking`; test `periodic_pulse_train` (`ambe/float/tia_102_baba/pitch.rs`).

#### `look_back_pitch_tracking` [@ANCHOR: look_back_pitch_tracking]

Looks for continuity with the past (Eq. 10-12). Among the candidate periods 21, 21.5, ..., 122 that lie within 0.8 to 1.2 times the previous frame's pitch, it takes the one with the smallest current error `E(P)` and returns it with the cumulative error `CE_B`: that error plus the previous two frames' errors. A stream's first frames pass `(100.0, 0.0)` for both previous entries, the standard's initial values.

| Argument | Type | Meaning |
|---|---|---|
| `error_fn` | `impl Fn(f64) -> f64` | The current frame's `E(P)`, normally `|p| frame.error_function(p)`. |
| `prev1` | `(f64, f64)` | The previous frame's final pitch and its error. |
| `prev2` | `(f64, f64)` | The frame before that: pitch (unused) and error. |

**Returns:** `(f64, f64)`: the look-back pitch `P_B` and the cumulative error `CE_B`. **Errors:** panics if no candidate lies within 0.8 to 1.2 times `prev1.0`, which cannot happen when that pitch is itself a candidate (it is always a prior result or 100.0). **Special concerns:** public and pure; calls `error_fn` for each candidate in range. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `pub fn look_back_pitch_tracking(error_fn: impl Fn(f64) -> f64, prev1: (f64, f64), prev2: (f64, f64)) -> (f64, f64)`. **See also:** `look_ahead_pitch_tracking`, `choose_initial_pitch_estimate`; test `error_function_is_much_larger_for_a_period_far_from_the_true_one` (`ambe/float/tia_102_baba/pitch.rs`).

#### `look_ahead_pitch_tracking` [@ANCHOR: look_ahead_pitch_tracking]

Looks at the two following frames, whose error functions can already be computed (Eq. 13-20). For each candidate `P0` it finds the cheapest chain of pitches for the next two frames, each within 0.8 to 1.2 times the one before, and the cumulative error `CE_F` is the sum of the three errors. It picks the `P0` with the smallest `CE_F`, then tests its sub-multiples `P0/2, P0/3, ...` (each snapped to the candidate grid, smallest first) against the three accept rules (Eq. 18: `CE_F` at most 0.85 and at most 1.7 times the reference; Eq. 19: at most 0.4 and 3.5 times; Eq. 20: at most 0.05) so that a pitch doubled by mistake is corrected. The ratio tests are written in multiplied-out form because `E` is floored at zero.

| Argument | Type | Meaning |
|---|---|---|
| `error_fn` | `impl Fn(f64) -> f64` | `E(P)` of the current frame. |
| `future1_error_fn` | `impl Fn(f64) -> f64` | `E1(P)` of the next frame. |
| `future2_error_fn` | `impl Fn(f64) -> f64` | `E2(P)` of the frame after that. |

**Returns:** `(f64, f64)`: the chosen period `P_F` and its `CE_F`. **Errors:** none. **Special concerns:** public and pure; each error function is sampled once over the 203 candidates and the nested minimum is built bottom-up, so the cost is small. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `pub fn look_ahead_pitch_tracking(error_fn: impl Fn(f64) -> f64, future1_error_fn: impl Fn(f64) -> f64, future2_error_fn: impl Fn(f64) -> f64) -> (f64, f64)`. **See also:** `look_back_pitch_tracking`, `choose_initial_pitch_estimate`; test `choose_initial_pitch_estimate_prefers_whichever_cumulative_error_is_smaller_otherwise` (`ambe/float/tia_102_baba/pitch.rs`).

#### `choose_initial_pitch_estimate` [@ANCHOR: choose_initial_pitch_estimate]

Makes the final pick between the two trackers (Eq. 21-23): the look-back pitch if its cumulative error is at most 0.48 or no larger than the look-ahead error, otherwise the look-ahead pitch. The first two conditions are kept as the standard's two separate rules (a confidence override, then a comparison) even though they choose the same thing; clippy's `if_same_then_else` is silenced for that reason.

| Argument | Type | Meaning |
|---|---|---|
| `p_hat_b` | `f64` | Look-back pitch. |
| `ce_b` | `f64` | Look-back cumulative error. |
| `p_hat_f` | `f64` | Look-ahead pitch. |
| `ce_f` | `f64` | Look-ahead cumulative error. |

**Returns:** `f64`, the initial pitch estimate (one of the two inputs). **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `pub fn choose_initial_pitch_estimate(p_hat_b: f64, ce_b: f64, p_hat_f: f64, ce_f: f64) -> f64`. **See also:** `look_back_pitch_tracking`, `look_ahead_pitch_tracking`; test `look_back_tracking_falls_back_to_the_spec_default_with_no_real_history` (`ambe/float/tia_102_baba/pitch.rs`).

### Pitch refinement (section 5.1.5)

#### `window_dft_16384` [@ANCHOR: window_dft_16384]

Returns `W_R(m)` (Eq. 30), the spectrum of the pitch refinement window at a 16384-point resolution. It sums the cosine terms of the window's 221 non-zero samples directly (the sine terms cancel by symmetry) instead of running a transform. Because it is even in `m` and queried thousands of times per frame, the half-line `m = 0..=8192` is tabulated once per process in a `OnceLock` and anything beyond is computed on demand.

| Argument | Type | Meaning |
|---|---|---|
| `m` | `i32` | Frequency index at 16384-point resolution; the sign is ignored (the function is even). |

**Returns:** `f64`, the real-valued window spectrum. **Errors:** none. **Special concerns:** `pub(crate)`; the first call builds the 8193-entry table (thread-safe through `OnceLock`, later calls only read it), so it is safe to call from several threads. No I/O. Used by `harmonic_amplitude`.

**Location:** `src/ambe/float/tia_102_baba/pitch_refinement.rs`. **Signature:** `pub(crate) fn window_dft_16384(m: i32) -> f64`. **See also:** `harmonic_amplitude`; test `harmonic_signal` (`ambe/float/tia_102_baba/pitch_refinement.rs`).

#### `RefinementFrame::sw_at` [@ANCHOR: RefinementFrame::sw_at]

Returns one bin of the frame spectrum `S_w(m)`, and zero outside `-127..=128`, so loops near the edge of the pitch range read "no energy there" instead of panicking.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&RefinementFrame` | The frame. |
| `m` | `i32` | Bin index, -127 to 128 inside the table. |

**Returns:** `Complex`; `Complex::ZERO` for an index outside the table. **Errors:** none. **Special concerns:** `pub(crate)` and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch_refinement.rs`. **Signature:** `pub(crate) fn sw_at(&self, m: i32) -> Complex`. **See also:** `RefinementFrame::new`; test `harmonic_signal` (`ambe/float/tia_102_baba/pitch_refinement.rs`).

#### `harmonic_amplitude` [@ANCHOR: harmonic_amplitude]

Estimates the complex amplitude `A_l(omega0)` of harmonic `l` (Eq. 26-28) as a least-squares fit: the sum over the bins of the harmonic's band (from `ceil(a_l)` up to but not including `ceil(b_l)`, the band edges at `l - 1/2` and `l + 1/2` times `omega0`) of `S_w(m)` times the window spectrum `W_R` at the matching offset, divided by the sum of `W_R` squared. An empty or vanishingly narrow band returns zero.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum. |
| `l` | `u32` | Harmonic number, 1 or more. |
| `omega0` | `f64` | Fundamental frequency in radians per sample. |

**Returns:** `Complex`, the amplitude of harmonic `l`. **Errors:** none. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch_refinement.rs`. **Signature:** `fn harmonic_amplitude(frame: &RefinementFrame, l: u32, omega0: f64) -> Complex`. **See also:** `SyntheticSpectrum`, `window_dft_16384`; test `harmonic_signal` (`ambe/float/tia_102_baba/pitch_refinement.rs`).

#### `refinement_error` [@ANCHOR: refinement_error]

Computes `E_R(omega0)` (Eq. 24): the squared distance between the real spectrum and the synthetic harmonic spectrum for a candidate pitch, summed from bin 50 up to the last bin covered by the harmonics the pitch implies (`0.9254 pi / omega0` harmonics at most). The encoder tries candidates around the half-sample pitch estimate and keeps the one with the smallest error.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum. |
| `omega0` | `f64` | Candidate fundamental frequency in radians per sample. |

**Returns:** `f64`, the sum of squared differences (0 or more). **Errors:** none. **Special concerns:** public and pure; cost grows with the number of harmonics, it is called for a handful of candidates per frame. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch_refinement.rs`. **Signature:** `pub fn refinement_error(frame: &RefinementFrame, omega0: f64) -> f64`. **See also:** `harmonic_amplitude`; test `harmonic_signal` (`ambe/float/tia_102_baba/pitch_refinement.rs`).

### Voiced/unvoiced decision (section 5.2)

#### `frequency_bands_count` [@ANCHOR: frequency_bands_count]

Returns `K_hat` (Eq. 34), the number of voiced/unvoiced bands for a frame with `l_hat` harmonics: `ceil(l_hat / 3)` for up to 36 harmonics and 12 above that. Each band covers three harmonics, except that the top band absorbs the rest.

| Argument | Type | Meaning |
|---|---|---|
| `l_hat` | `u32` | Number of harmonics in the frame, from `harmonics_count`. |

**Returns:** `u32`, the band count (at most 12). **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/vuv.rs`. **Signature:** `pub fn frequency_bands_count(l_hat: u32) -> u32`. **See also:** `determine_voicing`, `harmonics_count`; test `harmonics_count_matches_eq31_at_representative_omega0_values` (`ambe/float/tia_102_baba/vuv.rs`).

#### `voicing_measure` [@ANCHOR: voicing_measure]

Computes `D_k` (Eq. 35, and Eq. 36 for the top band): the share of a band's spectral energy that the harmonic model fails to explain, `sum |S_w - synthetic|^2 / sum |S_w|^2` over the band's bins. A value near 0 means voiced, near 1 unvoiced. A band with no energy at all counts as 1 (unvoiced). The top band extends to the last harmonic instead of stopping at harmonic `3k`.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum. |
| `k` | `u32` | Band number, 1-based. |
| `l_hat` | `u32` | Number of harmonics in the frame. |
| `omega0_hat` | `f64` | Refined fundamental in radians per sample. |
| `is_highest_band` | `bool` | True for band `K_hat`, which extends to harmonic `l_hat`. |

**Returns:** `f64`, `D_k` (0 voiced to about 1 unvoiced). **Errors:** none. **Special concerns:** public and pure; it builds a `SyntheticSpectrum` for the frame, so call it once per band. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/vuv.rs`. **Signature:** `pub fn voicing_measure(frame: &RefinementFrame, k: u32, l_hat: u32, omega0_hat: f64, is_highest_band: bool) -> f64`. **See also:** `voicing_threshold`, `determine_voicing`; test `harmonic_signal` (`ambe/float/tia_102_baba/vuv.rs`).

#### `update_xi_max` [@ANCHOR: update_xi_max]

Updates the loudness reference `xi_max` (Eq. 41), a slowly decaying maximum of frame energy. When the current frame energy `xi_0` exceeds the previous reference, the new value is the average of the two; otherwise it decays as `0.99 * old + 0.01 * xi_0` and is never allowed below 20000.

| Argument | Type | Meaning |
|---|---|---|
| `xi_max_prev` | `f64` | The reference after the previous frame (the caller supplies the initial value for the first frame). |
| `xi_0` | `f64` | The current frame's energy. |

**Returns:** `f64`, the new `xi_max`, at least 20000 in the decaying case. **Errors:** none. **Special concerns:** public and pure; the caller carries the state between frames. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/vuv.rs`. **Signature:** `pub fn update_xi_max(xi_max_prev: f64, xi_0: f64) -> f64`. **See also:** `determine_voicing`; test `energy_dependent_function_matches_eq42_in_both_branches` (`ambe/float/tia_102_baba/vuv.rs`).

#### `energy_dependent_function` [@ANCHOR: energy_dependent_function]

Computes `M(xi)` (Eq. 42), the loudness term of the voicing threshold: `(0.0025 xi_max + xi_0) / (0.01 xi_max + xi_0)`, scaled down by `sqrt(xi_LF / (5 xi_HF))` when the low-frequency energy is under five times the high-frequency energy. Quiet frames get a larger value, which makes the threshold more forgiving.

| Argument | Type | Meaning |
|---|---|---|
| `xi_max` | `f64` | The loudness reference from `update_xi_max`. |
| `xi_0` | `f64` | Frame energy. |
| `xi_lf` | `f64` | Low-frequency energy. |
| `xi_hf` | `f64` | High-frequency energy. |

**Returns:** `f64`, `M(xi)`. **Errors:** none; a zero `xi_hf` takes the unscaled branch. The denominator is positive because `update_xi_max` keeps `xi_max` at 20000 or more. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/vuv.rs`. **Signature:** `pub fn energy_dependent_function(xi_max: f64, xi_0: f64, xi_lf: f64, xi_hf: f64) -> f64`. **See also:** `voicing_threshold`; test `frequency_bands_count_matches_eq34_including_the_l_le_36_boundary` (`ambe/float/tia_102_baba/vuv.rs`).

#### `voicing_threshold` [@ANCHOR: voicing_threshold]

Computes `Theta(k, omega0)` (Eq. 37): band `k` is voiced when its measure `D_k` is below the threshold. The threshold is zero for every band after the first when the initial pitch error exceeds 0.5 (no band can then be voiced); otherwise it is `0.5625` (the band was voiced in the previous frame) or `0.45` (it was not), times `1 - 0.3096 (k - 1) omega0`, times `M(xi)`.

| Argument | Type | Meaning |
|---|---|---|
| `k` | `u32` | Band number, 1-based. |
| `omega0_hat` | `f64` | Refined fundamental in radians per sample. |
| `initial_pitch_error` | `f64` | The initial pitch error `E(P)` of the chosen pitch. |
| `previous_band_voiced` | `bool` | Whether band `k` was voiced in the previous frame. |
| `m_xi` | `f64` | `M(xi)` from `energy_dependent_function`. |

**Returns:** `f64`, the threshold (0 or more). **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/vuv.rs`. **Signature:** `pub fn voicing_threshold(k: u32, omega0_hat: f64, initial_pitch_error: f64, previous_band_voiced: bool, m_xi: f64) -> f64`. **See also:** `voicing_measure`, `determine_voicing`; test `voicing_measure_is_near_zero_for_the_first_band_of_a_real_harmonic_signal` (`ambe/float/tia_102_baba/vuv.rs`).

#### `determine_voicing` [@ANCHOR: determine_voicing]

Runs the whole voiced/unvoiced decision for a frame (Fig. 11): it computes `L` and `K`, the energy terms (`xi_lf`, `xi_hf`, `xi_0`), the updated `xi_max` and `M(xi)`, then one flag per band, voiced when `voicing_measure < voicing_threshold`. A previous frame with fewer bands (or none) reads as unvoiced for the missing bands, which is this implementation's choice because the standard is silent on it.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum. |
| `omega0_hat` | `f64` | Refined fundamental in radians per sample. |
| `initial_pitch_error` | `f64` | Error of the initial pitch estimate. |
| `xi_max_prev` | `f64` | Loudness reference from the previous frame. |
| `previous_v` | `&[bool]` | The previous frame's band flags (may be shorter or empty). |

**Returns:** `(Vec<bool>, f64)`: the per-band voiced flags (length `K_hat`) and the new `xi_max` to carry to the next frame. **Errors:** none. **Special concerns:** public and pure; the caller owns the cross-frame state (`xi_max`, flags). Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/vuv.rs`. **Signature:** `pub fn determine_voicing(frame: &RefinementFrame, omega0_hat: f64, initial_pitch_error: f64, xi_max_prev: f64, previous_v: &[bool]) -> (Vec<bool>, f64)`. **See also:** `encode_voicing_decisions`, `voicing_measure`, `voicing_threshold`, `update_xi_max`; test `voicing_measure_is_near_zero_for_the_first_band_of_a_real_harmonic_signal` (`ambe/float/tia_102_baba/vuv.rs`).

#### `encode_voicing_decisions` [@ANCHOR: encode_voicing_decisions]

Packs the per-band voiced flags into the quantizer value `b_hat_1` (Eq. 49): band 1 is the most significant of the `K` bits and a voiced band is a 1.

| Argument | Type | Meaning |
|---|---|---|
| `voiced` | `&[bool]` | The flags, band 1 first; length `K_hat` (at most 12). |

**Returns:** `u32`, the packed bits. **Errors:** none; more than 32 flags would overflow the shift (never produced, `K_hat` is at most 12). **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/parameter_encoding.rs`. **Signature:** `pub fn encode_voicing_decisions(voiced: &[bool]) -> u32`. **See also:** `determine_voicing`; test `decode_voicing_decisions_per_harmonic_matches_eq51s_own_literal_formula` (`ambe/float/tia_102_baba/parameter_encoding.rs`).

### Spectral amplitude estimation (section 5.3)

#### `voiced_amplitude` [@ANCHOR: voiced_amplitude]

Estimates the spectral amplitude of harmonic `l` for a voiced band (Eq. 43): the square root of the ratio of the signal's energy in the harmonic's band (bins `ceil(a_l)` up to but not including `ceil(b_l)`) to the window spectrum's energy over the same bins, so a pure sinusoid yields its amplitude. A band without window energy gives zero.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum `S_w(m)`. |
| `l` | `u32` | Harmonic number, 1 or more. |
| `omega0_hat` | `f64` | Refined fundamental in radians per sample. |

**Returns:** `f64`, the amplitude `M_l` (0 or more). **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/spectral_amplitude.rs`. **Signature:** `pub fn voiced_amplitude(frame: &RefinementFrame, l: u32, omega0_hat: f64) -> f64`. **See also:** `unvoiced_amplitude`, `estimate_spectral_amplitudes`; test `harmonic_signal` (`ambe/float/tia_102_baba/spectral_amplitude.rs`).

#### `unvoiced_amplitude` [@ANCHOR: unvoiced_amplitude]

Estimates the spectral amplitude of harmonic `l` for an unvoiced band (Eq. 44): the square root of the band's mean energy per bin divided by the window's tap sum, a flat noise-like level. An empty band (zero or negative width) gives zero.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum `S_w(m)`. |
| `l` | `u32` | Harmonic number, 1 or more. |
| `omega0_hat` | `f64` | Refined fundamental in radians per sample. |

**Returns:** `f64`, the amplitude `M_l` (0 or more). **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/spectral_amplitude.rs`. **Signature:** `pub fn unvoiced_amplitude(frame: &RefinementFrame, l: u32, omega0_hat: f64) -> f64`. **See also:** `voiced_amplitude`, `estimate_spectral_amplitudes`; test `voiced_amplitude_scales_linearly_with_signal_amplitude` (`ambe/float/tia_102_baba/spectral_amplitude.rs`).

#### `estimate_spectral_amplitudes` [@ANCHOR: estimate_spectral_amplitudes]

Estimates `M_hat_l` for every harmonic `1..=L`, choosing the voiced or unvoiced estimator by the harmonic's band, `min(ceil(l/3), K)`. A band missing from `voiced` reads as unvoiced.

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&RefinementFrame` | The frame spectrum `S_w(m)`. |
| `l_hat` | `u32` | Number of harmonics `L`. |
| `k_hat` | `u32` | Number of voiced/unvoiced bands `K`. |
| `omega0_hat` | `f64` | Refined fundamental in radians per sample. |
| `voiced` | `&[bool]` | Per-band flags from `determine_voicing`, band 1 first. |

**Returns:** `Vec<f64>` of `l_hat` amplitudes, harmonic 1 first. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/spectral_amplitude.rs`. **Signature:** `pub fn estimate_spectral_amplitudes(frame: &RefinementFrame, l_hat: u32, k_hat: u32, omega0_hat: f64, voiced: &[bool]) -> Vec<f64>`. **See also:** `voiced_amplitude`, `unvoiced_amplitude`, `determine_voicing`; test `unvoiced_amplitude_is_positive_for_a_real_signal` (`ambe/float/tia_102_baba/spectral_amplitude.rs`).

### Prediction, gain/block transforms and quantization (section 6)

The encoder does not send amplitudes directly; it sends the change from a prediction made out of the previous frame.
### Prediction, gain/block transforms and quantization (section 6)

#### `prediction_coefficient` [@ANCHOR: prediction_coefficient]

Returns the prediction coefficient `rho` (Eq. 55): the weight given to the previous frame's spectral amplitudes when predicting this frame's. It is 0.4 for up to 15 harmonics, `0.03 L - 0.05` for 16 to 24 harmonics, and 0.7 above 24. The encoder does not send amplitudes directly; it sends the change from this prediction.

| Argument | Type | Meaning |
|---|---|---|
| `l_hat_curr` | `u32` | Number of harmonics `L` of the current frame. |

**Returns:** `f64` between 0.4 and 0.7. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/prediction.rs`. **Signature:** `pub fn prediction_coefficient(l_hat_curr: u32) -> f64`. **See also:** `predicted_and_bias_correction`; test `reconstruct_log2_amplitude` (`ambe/float/tia_102_baba/prediction.rs`).

#### `previous_log2_amplitude` [@ANCHOR: previous_log2_amplitude]

Returns `log2` of the previous frame's spectral amplitude at index `j`, applying the standard's boundary rules: index 0 gives exactly 0 (Eq. 56) and indexes past the previous frame's last harmonic repeat that last value (Eq. 57).

| Argument | Type | Meaning |
|---|---|---|
| `previous_m` | `&[f64]` | The previous frame's amplitudes, harmonic 1 first; borrowed. |
| `l_hat_prev` | `u32` | Number of harmonics of the previous frame (the length of `previous_m` used). |
| `j` | `u32` | Harmonic index, 0 or more. |

**Returns:** `f64`, the base-2 logarithm. **Errors:** panics if `previous_m` is shorter than `l_hat_prev` or empty while `j` is 1 or more; a non-positive amplitude gives `-inf` or NaN (the caller keeps amplitudes positive). **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/prediction.rs`. **Signature:** `fn previous_log2_amplitude(previous_m: &[f64], l_hat_prev: u32, j: u32) -> f64`. **See also:** `predicted_and_bias_correction`; test `prediction_coefficient_matches_eq55_in_all_three_branches` (`ambe/float/tia_102_baba/prediction.rs`).

#### `predicted_and_bias_correction` [@ANCHOR: predicted_and_bias_correction]

Returns the two terms that the encoder (Eq. 54) and the decoder (Eq. 77) both need, computed once: the previous frame's log amplitude interpolated at harmonic `l`'s position on the previous frame's harmonic scale (Eq. 52-53) times `rho`, and the frame-wide bias, `rho / L` times the same interpolation summed over all harmonics. The two directions use them with opposite signs.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Harmonic of the current frame, 1 to `l_hat_curr`. |
| `l_hat_curr` | `u32` | Number of harmonics of the current frame. |
| `l_hat_prev` | `u32` | Number of harmonics of the previous frame. |
| `previous_m` | `&[f64]` | The previous frame's amplitudes. |

**Returns:** `(f64, f64)`: the predicted log2 amplitude of harmonic `l` and the bias correction. **Errors:** panics under the same conditions as `previous_log2_amplitude`. **Special concerns:** private and pure; the bias sum is recomputed for each `l`, which costs `L` interpolations per harmonic. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/prediction.rs`. **Signature:** `fn predicted_and_bias_correction(l: u32, l_hat_curr: u32, l_hat_prev: u32, previous_m: &[f64]) -> (f64, f64)`. **See also:** `prediction_coefficient`, `previous_log2_amplitude`; test `previous_log2_amplitude_applies_both_spec_boundary_assumptions` (`ambe/float/tia_102_baba/prediction.rs`).

#### `gain_vector_dct` [@ANCHOR: gain_vector_dct]

The second-stage 6-point transform of Eq. 61: `G_m = (1/6) sum_i R_i cos(pi (m-1)(i-0.5) / 6)` over the six per-block DC terms `R_i`, giving the gain vector `G_1..G_6`. `G_1` is the mean level and is quantized separately.

| Argument | Type | Meaning |
|---|---|---|
| `r_hat` | `&[f64; 6]` | The six block DC terms `R_i`. |

**Returns:** `[f64; 6]`, `G_1..G_6`. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/mod.rs`. **Signature:** `pub fn gain_vector_dct(r_hat: &[f64; 6]) -> [f64; 6]`. **See also:** `inverse_gain_vector_dct`; test `gain_vector_dct_of_a_constant_input_is_zero_except_the_first_coefficient` (`ambe/float/tia_102_baba/mod.rs`).

#### `partition_into_blocks` [@ANCHOR: partition_into_blocks]

Splits the `L` prediction residuals into six consecutive blocks whose lengths come from Annex J (Eq. 58-59), so that each block can be transformed and quantized on its own.

| Argument | Type | Meaning |
|---|---|---|
| `residuals` | `&[f64]` | The `L` residuals, harmonic 1 first; copied into the blocks. |
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<[Vec<f64>; 6]>`. **Errors:** `None` for `l` outside 9 to 56 or a residual slice whose length is not `l`. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/quantize.rs`. **Signature:** `pub fn partition_into_blocks(residuals: &[f64], l: u32) -> Option<[Vec<f64>; 6]>`. **See also:** `block_dct`, `block_lengths_for_l`; test `quantize_higher_order_coefficients` (`ambe/float/tia_102_baba/quantize.rs`).

#### `block_dct` [@ANCHOR: block_dct]

The per-block DCT of Eq. 60: `C_k = (1/J) sum_j c_j cos(pi (k-1)(j-0.5) / J)` for a block of any length `J`. An empty block gives an empty result. The first coefficient is the block's mean and becomes the DC term `R_i` for `gain_vector_dct`.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `&[f64]` | The block's residuals. |

**Returns:** `Vec<f64>` of the same length, `C_1..C_J`. **Errors:** none. **Special concerns:** public and pure; cost is `J` squared cosines. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/quantize.rs`. **Signature:** `pub fn block_dct(c: &[f64]) -> Vec<f64>`. **See also:** `inverse_block_dct`, `partition_into_blocks`; test `partition_into_blocks_refuses_a_mismatched_residual_count` (`ambe/float/tia_102_baba/quantize.rs`).

#### `saturating_uniform_quantize` [@ANCHOR: saturating_uniform_quantize]

The quantizer shared by Eq. 62 and 63: it divides by the step size, floors, and offsets by `2^(bits-1)`, with values below the range going to 0 and values above to `2^bits - 1` (saturation, never wrap). It needs at least 1 bit: Annex F never allocates 0 bits to a gain element, and the higher-order caller skips 0-bit entries before calling it.

| Argument | Type | Meaning |
|---|---|---|
| `value` | `f64` | The value to quantize. |
| `bits` | `u8` | Width of the result, 1 to 31. |
| `step_size` | `f64` | Quantizer step, positive. |

**Returns:** `u32` in `0..2^bits`. **Errors:** panics (shift overflow) if `bits` is 0; a zero `step_size` gives infinite quotient and saturates. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/quantize.rs`. **Signature:** `fn saturating_uniform_quantize(value: f64, bits: u8, step_size: f64) -> u32`. **See also:** `dequantize_uniform`; test `block_dct_of_a_constant_block_is_zero_except_the_first_coefficient` (`ambe/float/tia_102_baba/quantize.rs`).

#### `quantize_gain_vector` [@ANCHOR: quantize_gain_vector]

Quantizes the five non-DC gain elements `G_2..G_6` with the Annex F bit count and step size for the frame's `L`, returning each value together with its width so the bit-prioritization step cannot be given mismatched widths.

| Argument | Type | Meaning |
|---|---|---|
| `g_hat` | `&[f64; 6]` | The gain vector from `gain_vector_dct`; `G_1` is not quantized here. |
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<[(u32, u8); 5]>`: (quantizer value, bit width) for `G_2..G_6`. **Errors:** `None` for `l` outside 9 to 56. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/quantize.rs`. **Signature:** `pub fn quantize_gain_vector(g_hat: &[f64; 6], l: u32) -> Option<[(u32, u8); 5]>`. **See also:** `reconstruct_gain_vector`, `gain_bit_allocation`; test `end_to_end_pipeline_with_a_constant_residual_input_quantizes_to_the_zero_bin` (`ambe/float/tia_102_baba/quantize.rs`).

#### `higher_order_coefficient_positions` [@ANCHOR: higher_order_coefficient_positions]

Lists the `(block, position)` of every higher-order DCT coefficient `C_{i,k}` for `k >= 2`, in the order Annex G allocates bits: all of block 1 first, then block 2, and so on. The quantizer and the reconstruction both zip this list with the bit allocation table, so they agree on which value belongs where.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<Vec<(usize, usize)>>`: block index (0-based) and position `k` (1-based, from 2). **Errors:** `None` for `l` outside 9 to 56. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/quantize.rs`. **Signature:** `pub fn higher_order_coefficient_positions(l: u32) -> Option<Vec<(usize, usize)>>`. **See also:** `quantize_higher_order_coefficients`, `reconstruct_higher_order_coefficients`; test `quantize_gain_vector_element_uses_annex_f_and_stays_in_range` (`ambe/float/tia_102_baba/quantize.rs`).

#### `quantize_higher_order_coefficients` [@ANCHOR: quantize_higher_order_coefficients]

Quantizes the higher-order DCT coefficients (Eq. 63). The step size is the Table 3 multiplier for the coefficient's bit count times the Table 4 standard deviation for its position. Coefficients allocated 0 bits are not transmitted and are left out of the result.

| Argument | Type | Meaning |
|---|---|---|
| `dct_blocks` | `&[Vec<f64>; 6]` | The six blocks of DCT coefficients from `block_dct`. |
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<Vec<(u32, u8)>>`: (quantizer value, bit width) for each coefficient that carries bits, in Annex G order. **Errors:** `None` for an out-of-range `l` or inconsistent tables (the allocation and position lists differ in length, or a block is shorter than expected). **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/quantize.rs`. **Signature:** `pub fn quantize_higher_order_coefficients(dct_blocks: &[Vec<f64>; 6], l: u32) -> Option<Vec<(u32, u8)>>`. **See also:** `higher_order_coefficient_positions`, `reconstruct_higher_order_coefficients`; test `quantize_gain_vector_element_uses_annex_f_and_stays_in_range` (`ambe/float/tia_102_baba/quantize.rs`).

### Reconstruction (decoder, and the encoder's local decoder)

#### `dequantize_uniform` [@ANCHOR: dequantize_uniform]

The reverse of the quantizer, for Eq. 68 and 71: the centre of the quantizer bin, `step * (q - 2^(bits-1) + 0.5)`, and 0 when no bits were sent.

| Argument | Type | Meaning |
|---|---|---|
| `quantizer_value` | `u32` | The received integer. |
| `bits` | `u8` | Width in bits; 0 means nothing was sent. |
| `step_size` | `f64` | The step the quantizer used. |

**Returns:** `f64`, the reconstructed value. **Errors:** none. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/reconstruct.rs`. **Signature:** `fn dequantize_uniform(quantizer_value: u32, bits: u8, step_size: f64) -> f64`. **See also:** `saturating_uniform_quantize`; test `reconstruct_spectral_amplitudes` (`ambe/float/tia_102_baba/reconstruct.rs`).

#### `reconstruct_gain_vector` [@ANCHOR: reconstruct_gain_vector]

Rebuilds `G_1..G_6` (Eq. 68): `G_1` is the Annex E level at index `b_hat_2`, and `G_2..G_6` are dequantized with the same widths and steps the quantizer used.

| Argument | Type | Meaning |
|---|---|---|
| `b2` | `u8` | The `b_hat_2` index into the Annex E gain levels. |
| `gain_values` | `[u32; 5]` | Quantizer values of `G_2..G_6`. |
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<[f64; 6]>`. **Errors:** `None` for an invalid `b2` or `l`. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/reconstruct.rs`. **Signature:** `pub fn reconstruct_gain_vector(b2: u8, gain_values: [u32; 5], l: u32) -> Option<[f64; 6]>`. **See also:** `quantize_gain_vector`; test `block_dct_and_its_inverse_round_trip_real_asymmetric_inputs_of_varying_length` (`ambe/float/tia_102_baba/reconstruct.rs`).

#### `inverse_gain_vector_dct` [@ANCHOR: inverse_gain_vector_dct]

Recovers the six block DC terms `R_i` from the gain vector `G` (Eq. 69-70), the inverse of `gain_vector_dct`: a cosine sum with weight 1 for `G_1` and 2 for the rest.

| Argument | Type | Meaning |
|---|---|---|
| `g_hat` | `&[f64; 6]` | The gain vector `G_1..G_6`. |

**Returns:** `[f64; 6]`, `R_1..R_6`. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/reconstruct.rs`. **Signature:** `pub fn inverse_gain_vector_dct(g_hat: &[f64; 6]) -> [f64; 6]`. **See also:** `gain_vector_dct`; test `dequantize_uniform_matches_eq68_71_and_treats_zero_bits_as_zero` (`ambe/float/tia_102_baba/reconstruct.rs`).

#### `inverse_block_dct` [@ANCHOR: inverse_block_dct]

The inverse of `block_dct` for one block of any length (Eq. 73-74): a cosine sum with weight 1 for the first coefficient and 2 for the rest. An empty block gives an empty result.

| Argument | Type | Meaning |
|---|---|---|
| `dct_coeffs` | `&[f64]` | The block's DCT coefficients `C_1..C_J`. |

**Returns:** `Vec<f64>` of `J` residuals. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/reconstruct.rs`. **Signature:** `pub fn inverse_block_dct(dct_coeffs: &[f64]) -> Vec<f64>`. **See also:** `block_dct`; test `gain_vector_dct_and_its_inverse_round_trip_a_real_asymmetric_input` (`ambe/float/tia_102_baba/reconstruct.rs`).

#### `reconstruct_higher_order_coefficients` [@ANCHOR: reconstruct_higher_order_coefficients]

Dequantizes all higher-order coefficients (Eq. 71-72) into six blocks, taking one value per position that was allocated bits and leaving zero-bit positions at 0. The first slot of each block, the DC term, stays 0 here and is filled in by the caller from `R_i`.

| Argument | Type | Meaning |
|---|---|---|
| `quantized_values` | `&[u32]` | One value per position with a non-zero bit allocation, in Annex G order. |
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<[Vec<f64>; 6]>`. **Errors:** `None` if `l` is out of range, the tables are inconsistent, or the number of values does not match the positions that carry bits (too few, or values left over). **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/reconstruct.rs`. **Signature:** `pub fn reconstruct_higher_order_coefficients(quantized_values: &[u32], l: u32) -> Option<[Vec<f64>; 6]>`. **See also:** `quantize_higher_order_coefficients`; test `reconstruct_gain_vector_uses_annex_e_for_g1_and_annex_f_for_the_rest` (`ambe/float/tia_102_baba/reconstruct.rs`).

#### `reconstruct_spectral_amplitudes` [@ANCHOR: reconstruct_spectral_amplitudes]

The full decoding chain for the spectral amplitudes (Eq. 67-79): gain vector, inverse gain DCT, higher-order coefficients with `R_i` inserted as each block's DC term, inverse block DCTs to the residuals `T_l`, then adding the prediction from the previous frame in the log2 domain and exponentiating to get `M_l` for `l = 1..=L`. The encoder runs it too, so its history matches the decoder's.

| Argument | Type | Meaning |
|---|---|---|
| `b2` | `u8` | `b_hat_2`, the gain level index. |
| `gain_values` | `[u32; 5]` | Quantizer values of `G_2..G_6`. |
| `higher_order_quantized_values` | `&[u32]` | Values of the higher-order coefficients. |
| `l_hat_curr` | `u32` | Harmonics in this frame. |
| `l_hat_prev` | `u32` | Harmonics in the previous frame. |
| `previous_m` | `&[f64]` | The previous frame's amplitudes. |

**Returns:** `Option<Vec<f64>>` of `l_hat_curr` amplitudes. **Errors:** `None` for invalid inputs (any step above returning `None`, or a residual count that differs from `l_hat_curr`). **Special concerns:** public and pure; the caller keeps the previous frame's amplitudes between frames. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/reconstruct.rs`. **Signature:** `pub fn reconstruct_spectral_amplitudes(b2: u8, gain_values: [u32; 5], higher_order_quantized_values: &[u32], l_hat_curr: u32, l_hat_prev: u32, previous_m: &[f64]) -> Option<Vec<f64>>`. **See also:** `predicted_and_bias_correction`, `reconstruct_gain_vector`, `inverse_block_dct`; test `reconstruct_gain_vector_uses_annex_e_for_g1_and_annex_f_for_the_rest` (`ambe/float/tia_102_baba/reconstruct.rs`).

### Annex tables and lookups

#### `quantize_gain_index` [@ANCHOR: quantize_gain_index]

Returns `b_hat_2`, the index of the Annex E gain level (64 levels) closest to `G_1`, the mean level of the frame. On an exact tie the lower index wins. It is a linear search over the table.

| Argument | Type | Meaning |
|---|---|---|
| `g_hat_1` | `f64` | The gain vector's first element. |

**Returns:** `u8`, an index 0..=63. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/tables.rs`. **Signature:** `pub fn quantize_gain_index(g_hat_1: f64) -> u8`. **See also:** `reconstruct_gain_vector`; test `gain_quantizer_levels_is_strictly_monotonically_increasing` (`ambe/float/tia_102_baba/tables.rs`).

#### `block_lengths_for_l` [@ANCHOR: block_lengths_for_l]

Returns the six block lengths of Annex J for a frame with `L` harmonics. The lengths sum to `L` and never decrease with frequency. Quantization and reconstruction both use it to split and join the residual blocks.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<[u32; 6]>`. **Errors:** `None` outside 9 to 56. **Special concerns:** public and pure; a table lookup. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/tables.rs`. **Signature:** `pub fn block_lengths_for_l(l: u32) -> Option<[u32; 6]>`. **See also:** `partition_into_blocks`; test `gain_and_higher_order_bit_allocation_match_annex_f_g_for_recurring_l_values` (`ambe/float/tia_102_baba/tables.rs`).

#### `gain_bit_allocation` [@ANCHOR: gain_bit_allocation]

Returns Annex F's bit count and quantizer step size for gain element `m` of a frame with `L` harmonics. The quantizer and the reconstruction read the same table, which is how both sides agree on the widths.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Number of harmonics, 9 to 56. |
| `m` | `u32` | Gain element number, 2 to 6 (element 1 is coded with the Annex E levels instead). |

**Returns:** `Option<(u8, f64)>`: (bits, step size). **Errors:** `None` outside those ranges. **Special concerns:** public and pure; a table lookup. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/tables.rs`. **Signature:** `pub fn gain_bit_allocation(l: u32, m: u32) -> Option<(u8, f64)>`. **See also:** `quantize_gain_vector`, `reconstruct_gain_vector`; test `block_lengths_for_l_refuses_out_of_range_values_rather_than_guessing` (`ambe/float/tia_102_baba/tables.rs`).

#### `higher_order_bit_allocation` [@ANCHOR: higher_order_bit_allocation]

Returns Annex G's list of `L - 6` bit counts, one per higher-order coefficient, in the order of `higher_order_coefficient_positions`. Some entries are 0, meaning the coefficient is not transmitted.

| Argument | Type | Meaning |
|---|---|---|
| `l` | `u32` | Number of harmonics, 9 to 56. |

**Returns:** `Option<&'static [u8]>`, borrowed from the static table. **Errors:** `None` outside 9 to 56. **Special concerns:** public and pure; a table lookup. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/tables.rs`. **Signature:** `pub fn higher_order_bit_allocation(l: u32) -> Option<&'static [u8]>`. **See also:** `higher_order_coefficient_positions`; test `gain_bit_allocation_refuses_out_of_range_values_rather_than_guessing` (`ambe/float/tia_102_baba/tables.rs`).

#### `higher_order_step_multiplier` [@ANCHOR: higher_order_step_multiplier]

Returns Table 3, the quantizer step size as a multiple of the coefficient's standard deviation, for 1 to 10 bits (for example 0.40 at 4 bits).

| Argument | Type | Meaning |
|---|---|---|
| `bits` | `u8` | Bits allocated to the coefficient, 1 to 10. |

**Returns:** `Option<f64>`. **Errors:** `None` for 0 bits or more than 10. **Special concerns:** public and pure; a table lookup. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/tables.rs`. **Signature:** `pub fn higher_order_step_multiplier(bits: u8) -> Option<f64>`. **See also:** `higher_order_coefficient_sigma`; test `higher_order_bit_allocation_refuses_out_of_range_values_rather_than_guessing` (`ambe/float/tia_102_baba/tables.rs`).

#### `higher_order_coefficient_sigma` [@ANCHOR: higher_order_coefficient_sigma]

Returns Table 4, the standard deviation of the `k`th DCT coefficient of a block, for `k` 2 to 10, the same for every block. The step size of a coefficient is this times `higher_order_step_multiplier`.

| Argument | Type | Meaning |
|---|---|---|
| `k` | `u32` | Coefficient position within the block, 2 to 10. |

**Returns:** `Option<f64>`. **Errors:** `None` for `k` outside 2 to 10. **Special concerns:** public and pure; a table lookup. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/tables.rs`. **Signature:** `pub fn higher_order_coefficient_sigma(k: u32) -> Option<f64>`. **See also:** `higher_order_step_multiplier`; test `higher_order_step_multiplier_matches_table_3_and_refuses_out_of_range_bits` (`ambe/float/tia_102_baba/tables.rs`).

### Spectral amplitude enhancement and smoothing (sections 8 and 9)

The decoder improves the reconstructed amplitudes before synthesis, without feeding the result back into its prediction history.
### Spectral amplitude enhancement and smoothing (sections 8 and 9)

#### `weight` [@ANCHOR: weight]

Computes `W_l` of Eq. 107, the raw spectral enhancement factor of one harmonic from its amplitude and the two frame energies `R_M0` and `R_M1`: `sqrt(M_l) * (0.96 pi (R_M0^2 + R_M1^2 - 2 R_M0 R_M1 cos(omega0 l)) / (omega0 R_M0 (R_M0^2 - R_M1^2)))^0.25`. The caller limits it to 0.5 to 1.2.

| Argument | Type | Meaning |
|---|---|---|
| `m_l` | `f64` | Amplitude of the harmonic. |
| `l` | `f64` | Harmonic number. |
| `omega0_hat` | `f64` | Fundamental in radians per sample. |
| `r_m0` | `f64` | Frame energy `R_M0`. |
| `r_m1` | `f64` | Energy weighted by the harmonic's cosine, `R_M1`. |

**Returns:** `f64`, the unlimited weight (may be NaN or infinite when `R_M0^2 = R_M1^2`). **Errors:** none; it must not be called with `R_M0 = 0` (`enhance_spectral_amplitudes` returns early for a silent frame). **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/enhancement.rs`. **Signature:** `fn weight(m_l: f64, l: f64, omega0_hat: f64, r_m0: f64, r_m1: f64) -> f64`. **See also:** `enhance_spectral_amplitudes`; test `enhance_spectral_amplitudes_preserves_total_energy` (`ambe/float/tia_102_baba/enhancement.rs`).

#### `enhance_spectral_amplitudes` [@ANCHOR: enhance_spectral_amplitudes]

Improves the reconstructed amplitudes before synthesis (Eq. 105-110), without feeding the result back into the decoder's prediction history. Harmonics up to `L/8` are left alone, the others are multiplied by `W_l` limited to 0.5 to 1.2, and then everything is rescaled so the total energy equals the input's. A silent frame is returned unchanged, since the formulas would otherwise divide zero by zero.

| Argument | Type | Meaning |
|---|---|---|
| `spectral_amplitudes` | `&[f64]` | The reconstructed amplitudes `M_l`, harmonic 1 first; the length is `L`. |
| `omega0_hat` | `f64` | Fundamental in radians per sample. |

**Returns:** `Vec<f64>` of the same length. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/enhancement.rs`. **Signature:** `pub fn enhance_spectral_amplitudes(spectral_amplitudes: &[f64], omega0_hat: f64) -> Vec<f64>`. **See also:** `weight`, `SynthesisState::finalize_parameters`; test `energy_and_scaled_energy_match_eq105_106_at_a_hand_computed_value` (`ambe/float/tia_102_baba/enhancement.rs`).

#### `adaptive_voicing_threshold` [@ANCHOR: adaptive_voicing_threshold]

Computes `V_M` (Eq. 112), the level above which a harmonic's voiced/unvoiced decision is forced to voiced when the frame is damaged. The value is infinite (never force a decision) for a clean frame (error rate at most 0.005 and at most 4 errors), `45.255 S_E^0.375 / exp(277.26 rate)` for a mildly damaged one (rate at most 0.0125 and no errors corrected in `u_hat_4`), and `1.414 S_E^0.375` otherwise.

| Argument | Type | Meaning |
|---|---|---|
| `errors` | `&FrameErrors` | This frame's error estimate: `total`, `rate`, `golay_init`, `hamming_init`. |
| `s_e` | `f64` | The running local energy `S_E`. |

**Returns:** `f64`, the threshold; `f64::INFINITY` for a clean frame. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/enhancement.rs`. **Signature:** `pub fn adaptive_voicing_threshold(errors: &FrameErrors, s_e: f64) -> f64`. **See also:** `estimate_errors`, `SynthesisState::finalize_parameters`; test `errors_with` (`ambe/float/tia_102_baba/enhancement.rs`).

#### `update_amplitude_threshold` [@ANCHOR: update_amplitude_threshold]

Computes `tau_M` (Eq. 115), the limit on the amplitude sum used to smooth a damaged frame: 20480 for a clean frame (rate at most 0.005 and at most 6 errors), otherwise `6000 - 300 * errors + previous tau_M`.

| Argument | Type | Meaning |
|---|---|---|
| `errors` | `&FrameErrors` | This frame's error estimate. |
| `previous_tau_m` | `f64` | `tau_M` of the previous frame. |

**Returns:** `f64`, the new `tau_M`; the caller stores it for the next frame. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/enhancement.rs`. **Signature:** `pub fn update_amplitude_threshold(errors: &FrameErrors, previous_tau_m: f64) -> f64`. **See also:** `amplitude_smoothing_scale`; test `smooth_voicing_decision_only_ever_forces_voiced_never_unvoiced` (`ambe/float/tia_102_baba/enhancement.rs`).

#### `amplitude_smoothing_scale` [@ANCHOR: amplitude_smoothing_scale]

Computes `gamma_M` (Eq. 116), the scale that keeps the amplitude sum within `tau_M`: 1 when `tau_M` exceeds the amplitude sum, otherwise `tau_M / A_M`.

| Argument | Type | Meaning |
|---|---|---|
| `tau_m` | `f64` | The threshold from `update_amplitude_threshold`. |
| `a_m` | `f64` | The sum of the enhanced amplitudes `A_M`; must be positive when `tau_m` is not larger. |

**Returns:** `f64` in 0..=1. **Errors:** none; a zero `a_m` is not divided by unless `tau_m` is also zero or negative, so for normal inputs the result is finite. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/enhancement.rs`. **Signature:** `pub fn amplitude_smoothing_scale(tau_m: f64, a_m: f64) -> f64`. **See also:** `update_amplitude_threshold`; test `update_amplitude_threshold_matches_eq115_in_both_branches` (`ambe/float/tia_102_baba/enhancement.rs`).

#### `SynthesisState::finalize_parameters` [@ANCHOR: SynthesisState::finalize_parameters]

Chains the enhancement and smoothing steps into the final synthesis inputs: spectral amplitude enhancement (section 8), then the `S_E` update and the voiced/unvoiced smoothing with `V_M`, then the amplitude sum, `tau_M` and `gamma_M` scaling (section 9). It stores the result in `last_final_amplitudes` so a later repeated frame can reuse it.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut SynthesisState` | Updated: `s_e`, `tau_m` and `last_final_amplitudes`. |
| `reconstructed_amplitudes` | `&[f64]` | The decoded amplitudes `M_l`. |
| `omega0_tilde` | `f64` | The decoded fundamental in radians per sample. |
| `decoded_voiced` | `&[bool]` | Per-harmonic voiced flags; same length as the amplitudes. |
| `errors` | `&FrameErrors` | This frame's error estimate. |

**Returns:** `Option<(Vec<bool>, Vec<f64>)>`: the smoothed voiced flags and the final amplitudes. **Errors:** `None` if the two input lengths differ. **Special concerns:** private; mutates the decoder's cross-frame state, so frames must be fed in order and one `SynthesisState` belongs to one call stream (not shared between threads without outer locking). No I/O. No transmit side effects (the output is audio parameters).

**Location:** `src/ambe/float/tia_102_baba/synthesis.rs`. **Signature:** `fn finalize_parameters(&mut self, reconstructed_amplitudes: &[f64], omega0_tilde: f64, decoded_voiced: &[bool], errors: &FrameErrors) -> Option<(Vec<bool>, Vec<f64>)>`. **See also:** `enhance_spectral_amplitudes`, `adaptive_voicing_threshold`, `update_amplitude_threshold`, `amplitude_smoothing_scale`; test `synthesize_comfort_frame_does_not_perturb_the_shared_noise_state` (`ambe/float/tia_102_baba/synthesis.rs`).

### Speech synthesis (section 11)

#### `SynthesisState::synthesize_core` [@ANCHOR: SynthesisState::synthesize_core]

Produces the 160 output samples of one frame from the final synthesis parameters. It advances the shared noise generator by one frame (except before the first frame), runs the unvoiced and the voiced synthesizers, and adds them as Eq. 142, the unvoiced part multiplied by a per-mode gain that is 1.0 for the standard. Normal frames and repeated frames both end here.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut SynthesisState` | The decoder's synthesis state. |
| `omega0_tilde` | `f64` | Fundamental in radians per sample. |
| `voiced` | `&[bool]` | Per-harmonic voiced flags, harmonic 1 first. |
| `final_amplitudes` | `&[f64]` | Per-harmonic amplitudes after enhancement and smoothing; same length as `voiced`. |

**Returns:** `Option<[f64; 160]>`, the audio frame (floating point, scaled by the caller). **Errors:** `None` when the slices differ in length or have more than 56 harmonics (from the two sub-synthesizers). **Special concerns:** private; mutates the noise generator, the overlap history and the phase state, so frames must be synthesized in order from one thread at a time. No I/O. Not a transmit path (it makes audio, it does not key anything).

**Location:** `src/ambe/float/tia_102_baba/synthesis.rs`. **Signature:** `fn synthesize_core(&mut self, omega0_tilde: f64, voiced: &[bool], final_amplitudes: &[f64]) -> Option<[f64; N]>`. **See also:** `UnvoicedState::synthesize`, `VoicedState::synthesize`; test `synthesize_comfort_frame_does_not_perturb_the_shared_noise_state` (`ambe/float/tia_102_baba/synthesis.rs`).

#### `synthesis_window` [@ANCHOR: synthesis_window]

Evaluates the Annex I synthesis window `w_S(n)`: a trapezoid equal to 1 for `|n| <= 55`, falling linearly to 0 at `|n| = 105`, and 0 outside. It is computed by the formula `0.02 * (105 - |n|)` clamped to 0..1 instead of being read from a table.

| Argument | Type | Meaning |
|---|---|---|
| `n` | `i32` | Sample offset from the window centre. |

**Returns:** `f64` in 0.0..=1.0. **Errors:** none. **Special concerns:** public and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn synthesis_window(n: i32) -> f64`. **See also:** `UnvoicedState::synthesize`, `VoicedState::synthesize`; test `default` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

The unvoiced half uses a deterministic noise sequence (Eq. 117, `u(n+1) = (171 u(n) + 11213) mod 53125`, starting at 3147).
#### `NoiseState::step` [@ANCHOR: NoiseState::step]

Advances the noise recurrence by one value and slides the 209-value window by one (the oldest value is dropped).

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut NoiseState` | The generator, mutated. |

**Returns:** nothing. **Errors:** none. **Special concerns:** private; mutates the state. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `fn step(&mut self)`. **See also:** `NoiseState::advance_frame`; test `advance_noise_matches_a_hand_computed_sequence_from_the_real_seed` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `NoiseState::advance_frame` [@ANCHOR: NoiseState::advance_frame]

Moves the noise window on by one frame, 160 steps of the recurrence. `synthesize_core` calls it before every frame except the first, so each frame sees the next stretch of noise.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut NoiseState` | The generator, mutated. |

**Returns:** nothing. **Errors:** none. **Special concerns:** public; mutates the state (160 recurrence steps). Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn advance_frame(&mut self)`. **See also:** `NoiseState::step`; test `unvoiced_spectrum_band_edge_stays_in_range_for_every_valid_b0` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `NoiseState::at` [@ANCHOR: NoiseState::at]

Reads `u(relative)` from the noise window for `relative` in `-104..=104`. Both the unvoiced transform and the voiced phase randomisation read the same window.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&NoiseState` | The generator. |
| `relative` | `i32` | Position relative to the frame centre. |

**Returns:** `Option<i64>`, the noise value (0..53125). **Errors:** `None` outside `-104..=104`. **Special concerns:** public and read-only. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn at(&self, relative: i32) -> Option<i64>`. **See also:** `NoiseState::new`; test `advance_noise_matches_a_hand_computed_sequence_from_the_real_seed` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `unvoiced_dft` [@ANCHOR: unvoiced_dft]

Computes `U_w(m)` (Eq. 118): the 256-point DFT of the current frame's windowed noise `u(n) * w_S(n)` for `m = -128..=127` (note the one-bin offset from the analysis spectrum's range `-127..=128`, a real difference between Eq. 29 and Eq. 118). It reduces every product `m * n` to a shared table of the 256 complex exponentials (`twiddles`, computed once in a `OnceLock`). The source anchor `unvoiced_dft` sits on that `twiddles` helper; the function `unvoiced_dft` itself also carries the namespaced anchor `ham_digital_modes:float_tia_102_baba_unvoiced_synthesis_unvoiced_dft`.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | The generator; the window `-104..=104` must be present. |

**Returns:** `[Complex; 256]`, bins `m = -128..=127` at index `m + 128`. **Errors:** none (it expects the noise window to be full, which `NoiseState::new` guarantees; it would panic otherwise). **Special concerns:** private; about 256 * 209 complex multiply-adds per frame. The twiddle table is initialised once and shared (thread-safe). Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `fn unvoiced_dft(noise: &NoiseState) -> [Complex; 256]`. **See also:** `unvoiced_spectrum`; test `unvoiced_scaling_coefficient_matches_imbe_rs_own_hardcoded_constant` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `unvoiced_scaling_coefficient` [@ANCHOR: unvoiced_scaling_coefficient]

Returns the constant `gamma_w` (Eq. 121) that relates the pitch refinement window to the synthesis window, about 146.64. It is a constant of the two window definitions alone, not frame data, so it is computed once on first use and cached in a `OnceLock`; a test compares it with an independent implementation's hardcoded value.

| Argument | Type | Meaning |
|---|---|---|
| (none) | | |

**Returns:** `f64`, about 146.6432708. **Errors:** none. **Special concerns:** public; the first call computes it, later calls read the cache; thread-safe. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn unvoiced_scaling_coefficient() -> f64`. **See also:** `unvoiced_spectrum`; test `noise_state_new_fills_the_first_frames_window_starting_from_the_real_seed` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `unvoiced_spectrum` [@ANCHOR: unvoiced_spectrum]

Builds the shaped noise spectrum `U~_w(m)` (Eq. 119-120 and 124): all 256 bins start at zero; for each unvoiced harmonic, the noise spectrum inside its band (`ceil(a_l)` to `ceil(b_l)`) is rescaled so its mean power matches that harmonic's amplitude times `gamma_w`, and the matching negative-frequency bins get the same scaling. Voiced harmonics leave their band zero. Bands that reach past the Nyquist bin are clipped to 128.

| Argument | Type | Meaning |
|---|---|---|
| `noise` | `&NoiseState` | The generator. |
| `omega0_tilde` | `f64` | Fundamental in radians per sample. |
| `voiced` | `&[bool]` | Per-harmonic voiced flags. |
| `spectral_amplitudes` | `&[f64]` | Per-harmonic amplitudes, same length as `voiced`. |
| `gamma_w` | `f64` | The constant from `unvoiced_scaling_coefficient`. |

**Returns:** `Option<[Complex; 256]>`. **Errors:** `None` when `voiced` and `spectral_amplitudes` differ in length. **Special concerns:** private and pure apart from reading the noise window. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `fn unvoiced_spectrum(noise: &NoiseState, omega0_tilde: f64, voiced: &[bool], spectral_amplitudes: &[f64], gamma_w: f64) -> Option<[Complex; 256]>`. **See also:** `unvoiced_dft`, `unvoiced_time_domain`; test `unvoiced_scaling_coefficient_matches_imbe_rs_own_hardcoded_constant` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `unvoiced_time_domain` [@ANCHOR: unvoiced_time_domain]

Inverts the shaped noise spectrum with a 256-point inverse DFT (Eq. 125) and keeps the real part, which is the whole result because the spectrum is conjugate-symmetric.

| Argument | Type | Meaning |
|---|---|---|
| `spectrum` | `&[Complex; 256]` | The spectrum from `unvoiced_spectrum`, bins `-128..=127` at index `m + 128`. |

**Returns:** `[f64; 256]`, samples `n = -128..=127` at index `n + 128`. **Errors:** none. **Special concerns:** private and pure; about 256 * 256 complex multiply-adds per frame using the shared twiddle table. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `fn unvoiced_time_domain(spectrum: &[Complex; 256]) -> [f64; 256]`. **See also:** `time_domain_at`; test `unvoiced_spectrum_band_edge_stays_in_range_for_every_valid_b0` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `time_domain_at` [@ANCHOR: time_domain_at]

Reads one sample of the 256-sample unvoiced time-domain result for `n` in `-128..=127`, and returns 0 outside that range (the spec's convention that the sequence is zero elsewhere), so the overlap-add can index two shifted frames without bounds checks.

| Argument | Type | Meaning |
|---|---|---|
| `samples` | `&[f64; 256]` | The time-domain result. |
| `n` | `i32` | Sample offset. |

**Returns:** `f64`. **Errors:** none. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `fn time_domain_at(samples: &[f64; 256], n: i32) -> f64`. **See also:** `UnvoicedState::synthesize`; test `unvoiced_spectrum_band_edge_stays_in_range_for_every_valid_b0` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `UnvoicedState::synthesize` [@ANCHOR: UnvoicedState::synthesize]

Produces the 160 unvoiced samples of a frame (Eq. 117-126): it builds this frame's time-domain noise from `unvoiced_spectrum` and overlap-adds it with the previous frame's, each weighted by the synthesis window and normalised by the sum of the squared windows. The current time-domain result becomes the history for the next call.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut UnvoicedState` | Holds the previous frame's 256 time-domain samples; replaced. |
| `noise` | `&NoiseState` | The generator. |
| `omega0_tilde` | `f64` | Fundamental in radians per sample. |
| `voiced` | `&[bool]` | Per-harmonic voiced flags. |
| `spectral_amplitudes` | `&[f64]` | Per-harmonic amplitudes. |

**Returns:** `Option<[f64; 160]>`. **Errors:** `None` if the voicing and amplitude slices differ in length (the history is not changed in that case). **Special concerns:** public; mutates the history, so frames must be fed in order by one owner. No I/O. No transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn synthesize(&mut self, noise: &NoiseState, omega0_tilde: f64, voiced: &[bool], spectral_amplitudes: &[f64]) -> Option<[f64; N]>`. **See also:** `SynthesisState::synthesize_core`; test `unvoiced_spectrum_band_edge_stays_in_range_for_every_valid_b0` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

#### `delta_omega` [@ANCHOR: delta_omega]

Computes `Delta omega_l` (Eq. 137-138), the small frequency correction that makes a harmonic's phase ramp across the frame land exactly on the target phase: the phase error, after removing the nominal advance `(omega0_prev + omega0_curr) * l * 160 / 2` and wrapping into `[-pi, pi)`, divided by 160. It is a per-harmonic constant, so it is computed once per harmonic and frame.

| Argument | Type | Meaning |
|---|---|---|
| `phi_prev` | `f64` | Phase of the harmonic at the start of the frame. |
| `phi_curr` | `f64` | Target phase at the end of the frame. |
| `omega0_prev` | `f64` | Previous frame's fundamental in radians per sample. |
| `omega0_curr` | `f64` | This frame's fundamental. |
| `l` | `u32` | Harmonic number. |

**Returns:** `f64`, the frequency correction in radians per sample. **Errors:** none. **Special concerns:** private and pure. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/voiced_synthesis.rs`. **Signature:** `fn delta_omega(phi_prev: f64, phi_curr: f64, omega0_prev: f64, omega0_curr: f64, l: u32) -> f64`. **See also:** `VoicedState::synthesize`; test `default` (`ambe/float/tia_102_baba/voiced_synthesis.rs`).

#### `VoicedState::synthesize` [@ANCHOR: VoicedState::synthesize]

Produces the 160 voiced samples of a frame (Eq. 127-141) as a sum of sinusoids, one per harmonic. First every harmonic's phase is advanced (the phase accumulator `psi`, plus a random offset from the shared noise for harmonics above `L/4` that are in use). Then each harmonic is rendered according to whether it was voiced in the previous frame and is voiced now: not at all, faded out under the window, faded in under the window, or, if voiced in both, either the two halves cross-faded (for harmonic 8 and up, or a fundamental change of 10% or more) or one continuous sinusoid with interpolated amplitude and frequency. Every term is multiplied by 2 (Eq. 127). It then stores the frame's parameters as the history.

| Argument | Type | Meaning |
|---|---|---|
| `self` | `&mut VoicedState` | Holds the phase accumulators, the previous fundamental, flags and amplitudes; replaced at the end. |
| `noise` | `&NoiseState` | The generator, read for the phase randomisation. |
| `omega0_curr` | `f64` | This frame's fundamental in radians per sample. |
| `voiced` | `&[bool]` | Per-harmonic voiced flags. |
| `spectral_amplitudes` | `&[f64]` | Per-harmonic amplitudes, same length as `voiced`. |

**Returns:** `Option<[f64; 160]>`. **Errors:** `None` for mismatched slices or more than 56 harmonics (the history is not changed). **Special concerns:** public; mutates the history, so frames must be fed in order by one owner. No I/O. The amplitude interpolation shape is the identity for the standard and may be replaced for D-STAR and AMBE+2 by `set_amplitude_interpolation_shape`. No transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/voiced_synthesis.rs`. **Signature:** `pub fn synthesize(&mut self, noise: &NoiseState, omega0_curr: f64, voiced: &[bool], spectral_amplitudes: &[f64]) -> Option<[f64; N]>`. **See also:** `delta_omega`, `SynthesisState::synthesize_core`; test `eq134_branch_reduces_to_the_hand_computed_value_at_n_equals_zero` (`ambe/float/tia_102_baba/voiced_synthesis.rs`).

## Codec2 1600 decoder LSP (line spectral pair, a way of representing the speech filter) post-processing

The 1600 bps mode transmits one set of line spectral pairs (LSPs) per 40 ms, so after the scalar indexes are
dequantised the decoder repairs and spreads them, then interpolates them across the four 10 ms sub-frames.
All of these live in `src/codec2_1600/lsp_post.rs`; each has a float form and a Q23 integer twin that is
checked against it. LSP vectors have `LPC_ORD` = 10 entries, in radians (float) or Q23 radians (`i64`, 23
fractional bits). None of these functions does I/O, takes a lock, spawns a task or touches a transmitter; they
are pure transforms on a caller-owned array, called from the 1600 decoder (`Decoder::decode`,
`DecoderFixed::decode`, `DecoderFixed::decode_16k_fixed`).

## Codec2 1600 scalar LSP quantiser

`src/codec2_1600/lsp_quantiser.rs`. The ten LSP dimensions each have an evenly spaced codebook
(`start_hz + step_hz * index`), so quantising is a rounded division, not a table search. The codebooks are the
published Codec2 tables (`LSP_CB`: starts 225, 325, 500, 700, 950, 1100, 1500, 2300, 2500, 2900 Hz; steps 25, 25, 50,
100, 100, 100, 100, 100, 100, 200 Hz; 16 levels for dimensions 0 to 6, 8 for 7 and 8, 4 for 9). Every function is
pure and synchronous: no I/O, no locks, no transmitter involvement.

## Codec2 1600 encoder internals

`src/codec2_1600/mod.rs`. The 1600 encoder keeps a 320-sample (40 ms) history window `sn` and processes four 10 ms
sub-frames of 80 samples per 40 ms frame. The helpers below are private to the module and run only inside
`Encoder::encode` / `EncoderFixed::encode`; they are synchronous, take no locks and do no I/O.

## Bit packing primitives (3200 and 1600)

`src/codec2_3200/bits.rs`, shared by both frame formats. Bits are packed MSB-first within each byte, and any field wider
than one bit is Gray-coded; both are interoperability requirements of the Codec2 wire format.

## Codec2 3200 spectral pitch and voicing analysis (`src/codec2_3200/encoder_mbe.rs`)

`EncoderMbe` is the 3200 bit/s encoder for hosts with a floating-point unit, and the relay's M17 (an open digital voice mode) voice encoder. It
replaces `EncoderFixed`'s pitch bin and energy/zero-crossing voicing heuristic with the multi-band-excitation analysis
every Codec2 encoder in the wild uses (Griffin and Lim, 1988, as Codec2 applies it; Codec2-mod keeps it): the windowed
speech spectrum, a harmonic-sum pitch refinement and a harmonic-fit voicing decision. Energy and line spectral pairs
come from `EncoderFixed::lpc_fields`. It is an independent implementation from the method, not a translation of the
LGPL-2.1-only C (see `LICENSING.md`). On the four Open Speech Repository sentences it agrees with the Codec2-mod C
encoder on both voicing bits in 93 to 98 percent of frames (`EncoderFixed`: 6 to 15 percent) and on the pitch index
in 62 to 65 percent (`EncoderFixed`: 25 to 31), `tests/integration/codec2_3200_encoder_vs_reference.rs`. Cost: 47 s of speech in
62 ms on one x86-64 core (`EncoderFixed`: 29 ms; the C reference: 45 ms). Only with the `std` feature.

## Spectral envelope (decoder)

`src/codec2_3200/envelope.rs` turns eleven LPC coefficients plus a frame energy into one amplitude per
harmonic, by sampling the LPC synthesis filter's magnitude at each harmonic and applying an energy-preserving
formant-sharpening postfilter (the classic Chen and Gersho idea with `gamma = 0.5`, `beta = 0.2`). Each function has its own entry below.

## Fixed-point FFT, logarithm and trigonometry

Q23 means a signed integer holding a value times 2^23. These are the integer building blocks behind the fixed-point codec.

## Floating-point LPC analysis (reference, and the live 1600 encoder)

`src/codec2_3200/floating_reference/lpc.rs`. The reference LPC analysis that the live Codec2 1600 encoder also uses; each function has its own entry. `Autocorr` is `[f32; 11]` and `LpcCoeffs` is `[f32; 11]`.

## Pitch estimation

The pitch estimator squares the speech, removes DC, low-pass filters and decimates by 5, windows, transforms
and searches the spectrum for the strongest bin in the 50 to 400 Hz range, then corrects octave errors. Constants: the analysis buffer `M_PITCH` is 320 samples, each call adds `N_SAMP` = 80 new samples (10 ms at 8 kHz), the decimation factor `NLP_DEC` is 5 (so `NDEC` = 64 decimated samples), the FFT size `PE_FFT_SIZE` is 512 and one bin is 3.125 Hz. Each function has its own entry.

## Codec2 3200 quantisers

`src/codec2_3200/quantise.rs` and `floating_reference/quantise.rs`. Pitch (`Wo`) takes 7 bits over `2*pi/160` to `2*pi/20` radians, frame energy 5 bits over -10 to 40 dB, and the ten LSPs 5 bits each. Each function has its own entry.

## Decoder interpolation

`src/codec2_3200/interp.rs`: the pitch, energy and LSPs arrive per 20 ms but synthesis runs per 10 ms, so the half-way values are interpolated. Each function has its own entry.

## Spectral bridge numerics

### The envelope-driven high band (`Decoder::decode_16k`, 2026-11-07)

`codec2_3200::Decoder::decode_16k` extends the band above 4 kHz from the decoded spectral envelope, for voiced and
unvoiced sub-frames alike. The 1600 bit/s decoder and the fixed-point path keep `extrapolate_amplitudes` (voiced only,
slope fitted to the harmonic amplitudes); the fixed-point 3200 decoder has its own port (below). Measured on eleven real 16 kHz
voice recordings (FreeDV project samples), each downsampled to 8 kHz, encoded with `EncoderMbe` and decoded at 16 kHz
(4474 active 20 ms frames, energy of the 4-8 kHz band against the original; hams_com
`docs/reviews/M17_CODEC2_WOJCIECH_2026-11-06.md`, section 4):

| | Unvoiced frames: band energy error, log spectral distance | Voiced frames: same |
|---|---|---|
| Bridge off | -25.0 dB, 48.8 dB | -24.2 dB, 36.2 dB |
| `extrapolate_amplitudes` | -22.6 dB, 42.6 dB | -10.1 dB, 18.3 dB |
| Envelope-driven (this) | -5.5 dB, 16.3 dB | -5.0 dB, 16.2 dB |

The remaining 5 dB shortfall is not tuned away here (it would be fitted on the same recordings it is measured on).

### The envelope-driven high band, fixed point (`DecoderFixed::decode_16k_fixed`, 2026-11-07)

The integer port of the above, so the 16 kHz decode needs no floating point either (`no_std` with feature
`codec2_16k_bridge`). Same method in base-2 logarithms. Against the float decode of the same bitstreams (the four
OSR sentences encoded with `EncoderMbe`), the energy above 4.5 kHz differs by -0.06 to +0.02 dB on average and 0.16
to 0.32 dB frame by frame (`tests/integration/codec2_3200_16k_fixed_vs_float.rs`); the unvoiced noise phases come from different
generators, so the waveforms are not compared. The 1600 bit/s fixed decoder keeps `synthesize_subframe_sb_fixed`.

## Synthesis internals

`src/codec2_3200/synthesis.rs`.

## Codec2 3200 LPC analysis (`src/codec2_3200/lpc.rs`)

The 3200 bit/s encoder turns each windowed speech frame into ten line spectral frequencies (LSPs) in four steps:
autocorrelation, Levinson-Durbin to get linear prediction coefficients (LPCs), bandwidth expansion, and LPC-to-LSP
conversion. The decoder goes the other way with `lsp_to_lpc`. The integer path works in Q8.23 (`COEF_FRAC_BITS` = 23)
everywhere except inside the Levinson recursion, which uses Q8.40.

## AMBE fixed-point arithmetic primitives (`src/ambe/fixed/general/fixed_ops.rs`, `explog.rs`, `trig.rs`)

These are the integer-only building blocks of the fixed-point AMBE chain. **Q16.16** means a signed `i32` whose low 16 bits are
fractional (`real = value / 65536`). A **phase** is a wrapping `u32` where a full turn is `1 << 32`, so a quarter turn is `1 << 30`
and wrap-around is the modulo-2*pi reduction. Wide values are an `i64` with the same 16 fractional bits. None of these functions
blocks, allocates, takes a lock or panics for any input; they are pure and safe on any thread. Their tests live in
`tests/integration/ambe_fixed_general.rs` (an integration test, so the `f64` reference values never appear inside `src/ambe/fixed`).

| Function | Anchor | One line |
|---|---|---|
| `mul_q16` | `ambe_fixed_mul_q16` | Q16.16 product, rounded |
| `div_q16` | `ambe_fixed_div_q16` | Q16.16 quotient, truncated, saturating |
| `mul_q16_i64` | `ambe_fixed_mul_q16_i64` | Wide value times a Q16.16 scalar |
| `div_q16_i64` | `ambe_fixed_div_q16_i64` | Q16.16 ratio of two wide values |
| `sqrt_q16` | `ambe_fixed_sqrt_q16` | Square root of a Q16.16 value |
| `sqrt_wide_q16` | `ambe_fixed_sqrt_wide_q16` | Square root of a wide value, wide result |
| `log2_q16` | `ambe_fixed_log2_q16` | Base-2 logarithm by table and interpolation |
| `log2_q16_i64` | `ambe_fixed_log2_q16_i64` | The same for a wide positive value |
| `exp2_q16` | `ambe_fixed_exp2_q16` | `2^y` by table and interpolation |
| `quarter_sine_interp` | `ambe_fixed_quarter_sine_interp` | Interpolated quarter-wave sine table |
| `sin_q16` | `ambe_fixed_sin_q16` | Sine of a wrapping phase |
| `cos_pi_frac` | `ambe_fixed_cos_pi_frac` | `cos(pi * a * b / c)` for the DCT shapes |
| `radians_from_phase_q16` | `ambe_fixed_radians_from_phase_q16` | Phase to bounded Q16.16 radians |
| `radians_q32_from_phase` | `ambe_fixed_radians_q32_from_phase` | Phase to bounded Q32 radians |
| `round_div_to_u32` | `ambe_fixed_round_div_to_u32` | Rounded integer division to a phase |

## AMBE fixed-point arithmetic primitives (`src/ambe/fixed/general/fixed_ops.rs`, `explog.rs`, `trig.rs`)

### `ambe_fixed_mul_q16` [@ANCHOR: ambe_fixed_mul_q16]

**Purpose.** Multiply two Q16.16 numbers; used throughout the dequantize and synthesis chain.

```rust
pub fn mul_q16(a: i32, b: i32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `a`, `b` | `i32` | Q16.16 factors (`real = value / 65536`), passed by value. |

**Returns.** `(a * b) >> 16` with half an LSB (lower sideband) added first, computed in `i64` so the product itself never overflows. The final cast to `i32` wraps if the true result is outside `+-32768.0`; callers keep their operands scaled to avoid that.

**Special concerns.** Pure. Known limitation: for a negative product the half is subtracted and the shift floors, so such a result can be one count (1/65536) lower than round-to-nearest; filed as `night_shift_todo/low/ambe-fixed-mul-q16-negative-rounding-bias-*`. The test asserts the one-count bound, not exact negative results.

**See also.** `ambe_fixed_mul_q16_i64`, `ambe_fixed_div_q16`. Test: `mul_q16_rounds_to_nearest_and_tracks_f64`.

### `ambe_fixed_div_q16` [@ANCHOR: ambe_fixed_div_q16]

**Purpose.** Divide two Q16.16 numbers.

```rust
pub fn div_q16(a: i32, b: i32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `a` | `i32` | Q16.16 numerator. |
| `b` | `i32` | Q16.16 divisor. |

**Returns.** `(a << 16) / b` truncated toward zero, clamped to `i32::MIN..=i32::MAX`. A zero `b` gives `i32::MAX` when `a >= 0` and `i32::MIN` when `a < 0` (the crate's never-panic convention, where `f64` would give an infinity).

**Special concerns.** Pure, no panic. Truncates; it does not round. Test: `div_q16_truncates_toward_zero_and_saturates_on_zero_or_overflow_instead_of_panicking`.

### `ambe_fixed_mul_q16_i64` [@ANCHOR: ambe_fixed_mul_q16_i64]

**Purpose.** Multiply a wide value (for example the enhancement stage's `R_M0` or `S_E`) by a Q16.16 scalar without overflow.

```rust
pub fn mul_q16_i64(a: i64, b_q16: i32) -> i64
```

| Argument | Type | Meaning |
|---|---|---|
| `a` | `i64` | A value with 16 fractional bits, any `i64`. |
| `b_q16` | `i32` | Q16.16 scalar. |

**Returns.** The product with the same 16-fractional-bit convention, from an `i128` intermediate so `a * b` may exceed `i64::MAX`. Rounds the same way as `mul_q16` (same negative one-count bias). The final cast wraps if the result itself exceeds `i64`.

**Special concerns.** Pure, no panic. Test: `mul_q16_i64_keeps_a_product_that_overflows_i64_and_rounds_like_mul_q16`.

### `ambe_fixed_div_q16_i64` [@ANCHOR: ambe_fixed_div_q16_i64]

**Purpose.** A dimensionless Q16.16 ratio of two wide values that individually do not fit `i32`, for example `R_M1 / R_M0` or the final `sqrt(R_M0 / E_enh)` rescale.

```rust
pub fn div_q16_i64(a: i64, b: i64) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `a` | `i64` | Numerator, 16 fractional bits. |
| `b` | `i64` | Divisor, the same convention. |

**Returns.** The Q16.16 ratio `a / b`. Both operands are first shifted right together so the larger has at most 47 significant bits, then divided as in `div_q16`, so `a << 16` cannot overflow. Division by zero, or a divisor that shifts away to zero (the ratio is beyond `i32`), gives `i32::MAX` for a non-negative numerator and `i32::MIN` for a negative one. Other overflow clamps.

**Special concerns.** Pure, no panic. The shift drops low bits of both operands, a relative error below 2^-47. Test: `div_q16_i64_gives_the_ratio_of_wide_values_and_saturates_instead_of_panicking`.

### `ambe_fixed_sqrt_q16` [@ANCHOR: ambe_fixed_sqrt_q16]

**Purpose.** Square root of a Q16.16 value.

```rust
pub fn sqrt_q16(x: i32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i32` | Q16.16 value. |

**Returns.** `isqrt(x * 65536)` as Q16.16: the exact integer square root, so the result is the floor of the true root at the Q16.16 grid. `0` for a negative `x` (where `f64` gives NaN).

**Special concerns.** Pure, no panic, accurate to one count. Test: `sqrt_q16_is_exact_to_the_nearest_q16_value_and_is_zero_for_a_negative`.

### `ambe_fixed_sqrt_wide_q16` [@ANCHOR: ambe_fixed_sqrt_wide_q16]

**Purpose.** Square root of a wide non-negative value whose root also exceeds `i32` (the unvoiced-synthesis windowed-noise power).

```rust
pub fn sqrt_wide_q16(x_q16: i64) -> i64
```

| Argument | Type | Meaning |
|---|---|---|
| `x_q16` | `i64` | Wide value, 16 fractional bits. |

**Returns.** The root on the same wide convention. `0` for zero or negative input. The value `x << 16` is formed in `u128`; if it does not fit `u64`, its lowest `2k` bits are dropped, the exact root taken, and the result shifted left by `k`, a relative error far below 1e-9 at these magnitudes.

**Special concerns.** Pure, no panic for any `i64`. Test: `sqrt_wide_q16_handles_values_far_beyond_i32_and_is_zero_for_zero_or_negative`.

### `ambe_fixed_log2_q16` [@ANCHOR: ambe_fixed_log2_q16]

**Purpose.** Base-2 logarithm of a Q16.16 value, the basis of every fractional power in the chain (`x^p = 2^(p * log2 x)`).

```rust
pub fn log2_q16(x: i32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i32` | Positive Q16.16 value. |

**Returns.** `log2(x / 65536)` as Q16.16 (negative for inputs below 1.0). `i32::MIN` (a stand-in for minus infinity) when `x <= 0`. The leading 1 is located, the 30-bit fraction below it is split into an 8-bit table index (257-entry table in `explog_table`) and 22 bits of linear interpolation.

**Special concerns.** Pure, no panic. Error stays small in absolute terms across the whole range. Tests: `log2_q16_tracks_f64_across_many_decades`, `log2_q16_and_exp2_q16_hit_exact_powers_of_two`.

### `ambe_fixed_log2_q16_i64` [@ANCHOR: ambe_fixed_log2_q16_i64]

**Purpose.** `log2_q16` for a wide positive value whose integer part exceeds `i32` (about 9 to 4e8 for the enhancement stage's `R_M0` and `S_E`).

```rust
pub fn log2_q16_i64(x: i64) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `i64` | Positive value with 16 fractional bits. |

**Returns.** The same table and interpolation as `log2_q16`, so it returns exactly `log2_q16(x)` for any `x` that fits `i32`. `i32::MIN` for `x <= 0`.

**Special concerns.** Pure, no panic. Test: `log2_q16_i64_matches_log2_q16_where_both_apply_and_reaches_beyond_i32`.

### `ambe_fixed_exp2_q16` [@ANCHOR: ambe_fixed_exp2_q16]

**Purpose.** `2^y`, the inverse of `log2_q16`.

```rust
pub fn exp2_q16(y: i32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `y` | `i32` | Q16.16 exponent, may be negative. |

**Returns.** `2^(y / 65536)` as Q16.16, from a 257-entry table of `2^f` with linear interpolation, shifted by the integer part of `y`. Saturates to `i32::MAX` when the result would exceed `i32` (an integer part of 15 or more, or an overflow after the shift) and to `0` when the integer part is -63 or lower.

**Special concerns.** Pure, no panic. Relative precision falls for very negative `y` because the Q16.16 grid is fixed (a result near 2^-10 has about 6 significant bits); callers keep `y` above about -8. Tests: `exp2_q16_tracks_f64_within_its_comfortable_precision_range`, `log2_q16_and_exp2_q16_hit_exact_powers_of_two`, `exp2_q16_saturates_instead_of_overflowing_or_panicking`.

### `ambe_fixed_quarter_sine_interp` [@ANCHOR: ambe_fixed_quarter_sine_interp]

**Purpose.** The single table lookup under every sine and cosine; private to `trig`.

```rust
fn quarter_sine_interp(x: u32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `u32` | Angle within the first quadrant, `0..=1 << 30` (a phase). |

**Returns.** The sine of that angle as Q16.16 (`0..=65536`): the top 8 bits index the 257-entry quarter-wave table, the low 22 bits interpolate linearly; an index past the end returns the last entry (65536).

**Special concerns.** Pure, no panic. Tested through `sin_q16`: `sin_cos_q16_track_f64_across_a_dense_sweep`, `sin_cos_q16_hit_the_four_cardinal_angles_exactly_at_full_scale`.

### `ambe_fixed_sin_q16` [@ANCHOR: ambe_fixed_sin_q16]

**Purpose.** Sine of a phase, for the voiced-synthesis oscillators and the DCT sums; `cos_q16` is the same shifted by a quarter turn.

```rust
pub fn sin_q16(phase: u32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `phase` | `u32` | Wrapping phase, `1 << 32` is one turn. |

**Returns.** `sin` as Q16.16, `-65536..=65536`. The two top bits pick the quadrant and the remainder is folded into the one quarter-wave table, so the cardinal angles are exact (0, 65536, 0, -65536). Within 3 counts of `f64::sin` across a dense sweep.

**Special concerns.** Pure, no panic, any thread. Tests: the two named under `ambe_fixed_quarter_sine_interp`, and `sin_q16_never_exceeds_full_scale_magnitude`.

### `ambe_fixed_cos_pi_frac` [@ANCHOR: ambe_fixed_cos_pi_frac]

**Purpose.** `cos(pi * a * b / c)` for the integer-and-half-integer shapes of the 8-point and block DCTs.

```rust
pub fn cos_pi_frac(a: i64, b_times_2: i64, c: i64) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `a` | `i64` | Small non-negative integer. |
| `b_times_2` | `i64` | `2 * b`, odd (so `i - 0.5` is passed as `2 * i - 1`). |
| `c` | `i64` | Small positive integer; zero divides by zero and panics. |

**Returns.** The cosine as Q16.16. The exact integer ratio `a * b_times_2 / (2 * c)` is formed before the single conversion to a phase, so rounding does not compound. Within about 6 counts of `f64` for the DCT ranges (`a` 0..8, `b_times_2` 1..15, `c` 1..8).

**Special concerns.** Pure. The only panic is `c == 0`; the callers pass constants. Test: `cos_pi_frac_tracks_f64_for_the_dct_shapes_and_hits_a_half_turn_exactly`.

### `ambe_fixed_radians_from_phase_q16` [@ANCHOR: ambe_fixed_radians_from_phase_q16]

**Purpose.** Recover a bounded radian value from a wrapping phase accumulator, for the within-frame arithmetic in voiced synthesis.

```rust
pub fn radians_from_phase_q16(phase: u32) -> i32
```

| Argument | Type | Meaning |
|---|---|---|
| `phase` | `u32` | Wrapping phase. |

**Returns.** The angle in `(-pi, pi]` as Q16.16, from the phase read as `i32` and scaled by a 48-bit `pi`, rounded to nearest with ties away from zero. A half turn comes out as `-pi` (about -205887). It inverts `phase_from_radians_q16` within one count.

**Special concerns.** Pure, no panic. Test: `radians_from_phase_q16_inverts_phase_from_radians_q16_within_one_count`.

### `ambe_fixed_radians_q32_from_phase` [@ANCHOR: ambe_fixed_radians_q32_from_phase]

**Purpose.** The same recovery at 32 fractional bits, matching `phase_from_radians_q32` (pitch is carried at that precision).

```rust
pub fn radians_q32_from_phase(phase: u32) -> i64
```

| Argument | Type | Meaning |
|---|---|---|
| `phase` | `u32` | Wrapping phase. |

**Returns.** `(-pi, pi]` as an `i64` with 32 fractional bits, rounded to nearest, ties away from zero. `phase_from_radians_q32(radians_q32_from_phase(p)) == p` for every phase tried.

**Special concerns.** Pure, no panic. Test: `radians_q32_from_phase_recovers_a_bounded_radian_value_and_round_trips_the_phase`.

### `ambe_fixed_round_div_to_u32` [@ANCHOR: ambe_fixed_round_div_to_u32]

**Purpose.** The rounding step shared by `phase_from_radians_q16`, `_q16_i64` and `_q32`; private to `trig`.

```rust
fn round_div_to_u32(numerator: i128, denominator: i128) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `numerator` | `i128` | Angle scaled up so one turn is a whole number of `denominator`s. |
| `denominator` | `i128` | The 48-bit `pi`; nonzero. |

**Returns.** `numerator / denominator` rounded to nearest, ties away from zero, then truncated (wrapped) to `u32`, which is the modulo-one-turn reduction.

**Special concerns.** Pure; a zero `denominator` would panic, and the only callers pass the constant. Tested through the phase conversions: `radians_from_phase_q16_inverts_phase_from_radians_q16_within_one_count`, `radians_q32_from_phase_recovers_a_bounded_radian_value_and_round_trips_the_phase`.

## AMBE tone detection and tone synthesis (`src/ambe/{float,fixed/general}/tone_detect.rs`, `tone_synthesis.rs`)

The D-STAR and AMBE+2 encoders recognise a DTMF (touch-tone) digit or one sustained tone in a 20 ms frame (160 samples at 8 kHz) and send a tone frame in place of
a speech frame; the decoders turn a tone frame back into PCM. The float versions are the reference; the fixed versions are integer-only ports that
agree with them (identical decisions on 449 synthetic frames, amplitude within 0.002 percent). Rules matched to the real chip: a DTMF digit has index
`128 + row + 4 * col`; a single tone has index `round(f / 31.25)` for 400 to 3800 Hz and exactly 200 Hz (index 6, a purer fit required), and none at
100, 300 or 3900 Hz; the level field is `186 + 17 * log2(A / 4000)` for each tone's peak amplitude `A`. Everything here is pure and non-blocking;
`ToneSynthesizer` carries phase between calls, so one instance belongs to one stream and is not shared across threads without a lock.

## AMBE tone detection and tone synthesis (`src/ambe/{float,fixed/general}/tone_detect.rs`, `tone_synthesis.rs`)

### `ambe_float_tone_fit_sinusoid` [@ANCHOR: ambe_float_tone_fit_sinusoid]

**Purpose.** The amplitude of the best-fit sinusoid at one frequency in a frame (least squares, sine and cosine fitted together, so the phase does not matter); private, the building block of `detect_tone`.

```rust
fn fit_sinusoid(x: &[f64], hz: f64) -> f64
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `&[f64]` | The frame's samples in PCM units; any length (the detector passes 160). |
| `hz` | `f64` | The test frequency in hertz at the 8 kHz sample rate. |

**Returns.** The fitted peak amplitude, in PCM units. `0.0` when the normal equations are degenerate (determinant below 1e-9: a frame too short to tell sine from cosine).

**Special concerns.** Pure. Cost is O(`x.len()`); `detect_tone` calls it about 8 times for DTMF plus about 300 for the scan. Tested through `detect_tone`: `detects_every_dtmf_digit_with_the_chip_index_and_level`, `single_tone_index_and_levels_match_the_chip`, `chip_non_detections_are_reproduced_and_speech_like_frames_are_rejected`.

### `ambe_float_tone_explained_fraction` [@ANCHOR: ambe_float_tone_explained_fraction]

**Purpose.** How much of a frame's energy sinusoids at the given frequencies account for; separates a real tone from voiced speech whose fundamental dominates a frame.

```rust
fn explained_fraction(x: &[f64], hzs: &[f64]) -> (f64, Vec<f64>)
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `&[f64]` | Frame samples. |
| `hzs` | `&[f64]` | Frequencies to fit, each independently (adequate for well separated tones). |

**Returns.** `(fraction, amplitudes)`: the sum of `a * a / 2 * len` over the fits divided by the frame's energy, capped at 1.5, and `0.0` for a silent frame; and each fit's amplitude.

**Special concerns.** Pure. The thresholds applied to it are `0.85` for DTMF, `SINGLE_TONE_MIN_EXPLAINED_FRACTION` (0.99) and, for 200 Hz, `LOW_TONE_MIN_EXPLAINED_FRACTION` (0.999). Tests: as for `fit_sinusoid`.

### `ambe_float_tone_detect` [@ANCHOR: ambe_float_tone_detect]

**Purpose.** Decide whether one frame is a DTMF digit or a single tone, as the chip's tone detector does; the encoders call it for every frame.

```rust
pub fn detect_tone(frame: &[f64]) -> Option<Detection> // Detection { tone: DetectedTone, amplitude: f64 }
```

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&[f64]` | Exactly `FRAME` (160) PCM samples. |

**Returns.** `None` for any other length, a frame quieter than a 100-amplitude sine, speech, noise or silence. `Some(Detection)`: `DetectedTone::Dtmf { row, col }` when the strongest row and column tones both exceed 100, are within a factor of 3, and explain over 85 percent of the energy (amplitude: their mean); otherwise `DetectedTone::Single { index, hz }` from a 12.5 Hz coarse scan of 150 to 3900 Hz refined in 1 Hz steps, when the amplitude exceeds 100 and the fit explains over 99 percent, and the index is 13 to 122 or the pure 200 Hz case (index 6, within 3 Hz, over 99.9 percent).

**Special concerns.** Pure, no panic, no state. About 300 frame fits per call, so the cost is a few hundred thousand multiply-adds per frame. Tests: `detects_every_dtmf_digit_with_the_chip_index_and_level`, `single_tone_index_and_levels_match_the_chip`, `chip_non_detections_are_reproduced_and_speech_like_frames_are_rejected`.

### `ambe_fixed_tone_fit_sinusoid` [@ANCHOR: ambe_fixed_tone_fit_sinusoid]

**Purpose.** The fixed-point `ambe_float_tone_fit_sinusoid`: sums `sin`/`cos` products in `i64` and solves the 2x2 normal equations in `i128`; private.

```rust
fn fit_sinusoid(x: &[i16], hz_q16: i32) -> (i64, i64)
```

| Argument | Type | Meaning |
|---|---|---|
| `x` | `&[i16]` | Frame samples. |
| `hz_q16` | `i32` | The test frequency, Q16.16 hertz; the phase step is `hz / 8000` turns as a wrapping `u32`. |

**Returns.** `(amplitude_q16, amplitude_squared_q16)`, Q16.16 in `i64` (two full-scale tones can exceed an `i32` Q16.16). `(0, 0)` for a degenerate determinant. Pure, no panic. Tests: as for `ambe_fixed_tone_detect`.

### `ambe_fixed_tone_volume_for_amplitude` [@ANCHOR: ambe_fixed_tone_volume_for_amplitude]

**Purpose.** The level field of a tone frame for a per-tone amplitude: `round(186 + 17 * log2(A / 4000))`.

```rust
pub fn volume_for_amplitude_q16(amplitude_q16: i64) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `amplitude_q16` | `i64` | Per-tone peak amplitude, Q16.16 PCM units; raised to at least 1.0 first. |

**Returns.** The field, clamped to `0..=255` (500 gives 135, 1000 gives 152, 12000 gives 213). Pure, no panic; uses `log2_q16_i64`. Tests: `detects_every_dtmf_digit_with_the_chip_index_and_level`, `single_tone_index_and_levels_match_the_chip`.

### `ambe_fixed_tone_detect` [@ANCHOR: ambe_fixed_tone_detect]

**Purpose.** The fixed-point `ambe_float_tone_detect`, with every threshold decided on squared quantities by cross-multiplication so no division or square root enters a decision.

```rust
pub fn detect_tone(frame: &[i16]) -> Option<Detection> // Detection { tone: DetectedTone, amplitude_q16: i64 }
```

| Argument | Type | Meaning |
|---|---|---|
| `frame` | `&[i16]` | Exactly `FRAME` (160) samples. |

**Returns.** The same decisions as the float detector (see its entry): `None` for a wrong length, total energy below 800000, or anything that is not a tone; `Dtmf { row, col }` with `amplitude_q16` the mean of the two; `Single { index, hz_q16 }` (the measured frequency, Q16.16 Hz) with the 99 percent, and 99.9 percent at 200 Hz, explained-energy tests. Ties for the strongest row or column resolve to the last, like the float's `max_by`.

**Special concerns.** Pure, no panic, no state; same cost as the float version. Tests: `detects_every_dtmf_digit_with_the_chip_index_and_level`, `single_tone_index_and_levels_match_the_chip`, `chip_non_detections_are_reproduced_and_speech_like_frames_are_rejected`; the cross-check against the float detector is `tests/integration/ambe_fixed_tone_detect.rs`.

### `ambe_float_tone_synthesize` [@ANCHOR: ambe_float_tone_synthesize]

**Purpose.** One 20 ms frame of one or two sinusoids, with the phase kept between frames so a held tone is continuous; `dtmf` calls it with a row and a column.

```rust
impl ToneSynthesizer { pub fn synthesize(&mut self, freqs_hz: &[f64], peak: f64) -> [f64; N] }
```

| Argument | Type | Meaning |
|---|---|---|
| `freqs_hz` | `&[f64]` | One or two frequencies in hertz; only the first two are used, slot `i` keeps its own phase. |
| `peak` | `f64` | The amplitude of each tone, PCM units. |

**Returns.** The `N` (160) samples, the sum of the tones. Each slot's phase is reduced modulo 2 pi and stored for the next call; `reset` clears it. Pure apart from that stored phase; no panic. Tests: `single_tone_lands_on_its_frequency_with_requested_peak`, `phase_is_continuous_across_frames`.

### `ambe_fixed_dstar_tone_amplitude` [@ANCHOR: ambe_fixed_dstar_tone_amplitude]

**Purpose.** The per-tone peak amplitude for a D-STAR tone frame's 8-bit volume field: the chip's measured curve `3268 * exp(0.04084 * (volume - 180))`.

```rust
pub fn dstar_tone_amplitude_q16(volume: u32) -> i64
```

| Argument | Type | Meaning |
|---|---|---|
| `volume` | `u32` | The volume field, 0 to 255. |

**Returns.** The peak in Q16.16 PCM units, clamped to 32767 (the chip saturates near volume 238). Evaluated as `3268 * 2^y` with the integer part of `y` applied as a shift, so the extremes do not saturate `exp2_q16`. Within 4 percent of the chip's measured peaks at volumes 120, 150, 180 and 210, and exactly 3268 at 180. Pure, no panic. Test: `dstar_levels_match_the_chip_measurements`.

### `ambe_fixed_dstar_tone_volume_for_amplitude` [@ANCHOR: ambe_fixed_dstar_tone_volume_for_amplitude]

**Purpose.** The inverse of `dstar_tone_amplitude_q16`: the volume field an encoder writes for a detected tone amplitude.

```rust
pub fn dstar_tone_volume_for_amplitude_q16(amplitude_q16: i64) -> u32
```

| Argument | Type | Meaning |
|---|---|---|
| `amplitude_q16` | `i64` | Per-tone peak, Q16.16 PCM units; values below 1.0 are treated as 1.0. |

**Returns.** `round(180 + log2(A / 3268) / slope)` clamped to `0..=255`. Round-trips every volume from 60 to 230 exactly. Pure, no panic. Test: `dstar_tone_volume_inverts_the_amplitude_curve`.

### `ambe_fixed_tone_synthesize` [@ANCHOR: ambe_fixed_tone_synthesize]

**Purpose.** The fixed-point `ambe_float_tone_synthesize`: the phase accumulator is a wrapping `u32` in turns, so continuity across frames costs nothing.

```rust
impl ToneSynthesizer { pub fn synthesize(&mut self, freqs_hz_q16: &[i32], peak_q16: i64) -> [i64; N] }
```

| Argument | Type | Meaning |
|---|---|---|
| `freqs_hz_q16` | `&[i32]` | One or two frequencies in Q16.16 hertz (only the first two are used; a negative one is treated as 0). |
| `peak_q16` | `i64` | Each tone's peak, Q16.16 PCM units. |

**Returns.** The `N` (160) samples in Q16.16 (`i64`), the sum of the tones, each sample rounded to nearest. The stored phases advance by `N` steps. `synthesize_hz` and `dtmf` wrap it. Pure apart from the phase; no panic. Test: `single_tone_has_requested_peak_and_continuous_phase`.

## Mercury-compatible modem internals (`src/mercury/`)

Overview, provenance and the per-function stories: `docs/stories/mercury_modem.md`. The structures below are cited by their anchors (ADR 0090).

## Mercury-compatible modem internals (`src/mercury/`)

### `Mode` [@ANCHOR: mercury_ofdm_mode]
**Purpose.** The parameters of one OFDM data mode (DATAC13, QAM16C2 and the others): everything that differs between modes. All of the modem's other tables and sizes derive from it, and nothing else varies per mode. A `static` table `MODES` holds one per supported mode; `mode_by_name` finds one. Immutable, `Sync`, never serialized.

| Field | Meaning |
|---|---|
| `name`, `index` | The mode's name and Mercury's `-m` mode index. |
| `nc`, `ns`, `np` | Data carriers; symbols per frame (the first is the pilot row); frames per packet. |
| `bps` | Bits per constellation point: 2 (QPSK) or 4 (16QAM). |
| `ts`, `tcp` | Symbol body and cyclic prefix durations in seconds. |
| `nuw`, `uw_len`, `uw_tail` | Unique word length in bits; how many bits of the fixed 24 bit word are copied in (16 or 24); whether it is copied again to end at the last bit. |
| `code` | Name of the LDPC code (a data file under `src/mercury/data/`). |
| `amp`, `clip1`, `clip2` | Transmit scale, the clipper drive before and the gain after the band-pass filter. |
| `filter`, `centred` | The band-pass prototype's name; whether the filter is centred on the mean carrier frequency instead of 1500 Hz. |

### `Code` [@ANCHOR: mercury_ofdm_code]
**Purpose.** One accumulator (repeat-accumulate) LDPC code, loaded from its data file: the parity table that both the encoder (`parity`) and the decoder (`decode`) walk. It is read only after construction; building one parses the table (about 6500 rows for the largest), so a caller builds it once per mode.

| Field | Meaning |
|---|---|
| `k` | Information bits of the full code (code length minus parity bits). |
| `npar` | Parity bits of the full code; also the number of rows. |
| `rows` | Private. For each parity bit, the indices of the information bits it covers (parity bit p is the previous parity bit XOR these). |

### `Geometry` [@ANCHOR: mercury_ofdm_geometry_sizes]
**Purpose.** The sizes and tables derived from a `Mode` and its `Code` by `Mode::geometry`, so they are computed once and used by both the transmitter and the receiver. Plain data; never changes after construction.

| Field | Meaning |
|---|---|
| `m`, `ncp`, `sps`, `spf` | Samples in a symbol body, in the cyclic prefix, in a whole symbol, in a whole frame. |
| `bits_per_frame`, `bits_per_packet` | Data bits (pilot rows excluded) in a frame and in a packet. |
| `coded_bits`, `data_bits` | Codeword length sent, and the frame bits (payload and CRC) it carries; `data_bits` is a whole number of bytes. |
| `nlower` | Index of the first carrier column; column c sits at `(nlower + c)` symbol-rates above 0 Hz. |
| `uw_bits`, `uw_sym_at` | The unique word's bits, and the constellation point positions it occupies in the packet. |

### `Tx` [@ANCHOR: mercury_ofdm_tx]
**Purpose.** A transmitter and receiver for one mode: it owns the code, the geometry, the tuned band-pass filter and its history, and the twiddle table. `burst` takes `&mut self` because the filter carries its state from burst to burst, as the radio's does; the receiver methods take `&self`. Not thread-safe to share for transmitting; one instance belongs to one transmit path.

| Field | Meaning |
|---|---|
| `mode`, `code`, `g` | The mode, its loaded code and its geometry. |
| `taps`, `hist` | Private. The complex band-pass taps and the last input samples the filter saw. |
| `tw` | Private. The unit-circle table of `m` points the symbol transform uses. |

### `Decoded` [@ANCHOR: mercury_ofdm_decoded]

One frame the OFDM receiver took from the audio, returned only when its CRC passed. The fields are listed in the table above; `start` and `offset_hz` let a caller place the burst in time and frequency, and `snr_db` is what a poll answer reports to the other station. A transmission that fails the CRC produces no `Decoded` at all.

**Purpose.** What `Tx::demodulate` returns when it reads a frame: the frame and where and at what dial offset it was found. Plain data, owned by the caller.

| Field | Meaning |
|---|---|
| `frame` | The frame bytes: payload followed by its 2 byte CRC (already checked). |
| `start` | Sample index in the input where the known preamble was found (the band-pass delays it by half its length). |
| `offset_hz` | The dial offset estimated, in hertz. |
| `snr_db` | The packet's SNR in 3 kHz in dB (`Tx::snr3k`), what a poll's SNR code carries. |


#### `Session::call_progress` [@ANCHOR: mercury_session_call_progress]
**Purpose.** While a `CONNECT` is calling, queues the host's `BITRATE` progress line (`Host::CallBitrate`) on the first CALL and every 20 s after, as Mercury does, so a host's idle timer does not run out. The modem calls it on every tick, also while a CALL is on the air; outside the calling state it does nothing. **Input:** `now` in ms. **Output:** none (the line is taken with the other host events).

## Data structures

### `SlotCall` [@ANCHOR: ham_digital_modes_dmr_slot_call]

`src/dmr_lc.rs`. What is remembered about the call on one DMR time slot. `stream` is the stream identifier of the current call (a change starts afresh), `embedded` collects the link control spread over the voice bursts, `alias` assembles the talker alias from its blocks, and `told` is the alias last reported, so it is announced again only when it changes.

### `Code` [@ANCHOR: ham_digital_modes_fst4_code]

`src/fst4/ldpc.rs`. One of the two FST4 LDPC codes with its tables expanded for use. `k` is the number of information bits including the CRC (101 or 74). `rows[i]` is the mask of information bits XORed to give parity bit `i`. `checks` lists the bits of each parity check, and `bit_checks` gives each bit its three checks with the bit's position in each check's list.

### `Bits` [@ANCHOR: ham_digital_modes_fst4_bits]

`src/fst4/ldpc.rs`. A bit vector of up to 256 bits held as four 64-bit words, bit `i` being bit `i % 64` of word `i / 64`. The FST4 decoder's ordered-statistics step uses it for code words of length 240, so that XOR of whole rows takes four operations.

### `Mode` [@ANCHOR: ham_digital_modes_fst4_mode]

`src/fst4/rx.rs`. Which of the two related modes to listen for. `Fst4` carries the 77-bit messages with the LDPC(240,101) code used for contacts. `Fst4w` carries 50-bit beacon messages with the LDPC(240,74) code. The choice selects the code and the message unpacking.

### `Decode` [@ANCHOR: ham_digital_modes_fst4_decode]

`src/fst4/rx.rs`. One decoded FST4 or FST4W transmission. `text` is the message, `freq_hz` the frequency of tone 0, `dt_s` the start relative to the nominal start (1.0 s into the period, 0.5 s for 15 s periods) in seconds, and `snr_db` the signal-to-noise ratio in 2500 Hz estimated from tone powers, which saturates for strong signals.

### `Sync` [@ANCHOR: ham_digital_modes_fst4_sync]

`src/fst4/rx.rs`. Where a transmission starts in the baseband and how far off its carrier is. `start` is the sample, at the baseband rate, of the first symbol; `offset_hz` the offset of the signal's centre from the baseband's zero; and `score` the sum over the five sync words of the magnitude of the coherent correlation, used to rank candidates.

### `Decoded` [@ANCHOR: ham_digital_modes_ft4_decoded]

`src/ftx/ft4_rx.rs`. One decoded FT4 message. `text` is the message, `freq` the frequency of tone 0 in Hz, `dt` the start of the first symbol relative to the nominal 0.5 s in seconds, `sync` the fraction of sync-symbol power on the expected tones (0.25 is noise), and `snr_db` the signal-to-noise estimate in 2500 Hz.

### `Decoded` [@ANCHOR: ham_digital_modes_ft8_decoded]

`src/ftx/ft8_rx.rs`. One decoded FT8 message. `text` is the message, `freq` the frequency of tone 0 in Hz, `dt` the start of the first symbol relative to the nominal 0.5 s in seconds, `sync` the fraction of sync-symbol power on the expected tones (0.125 is noise, there being eight tones), and `snr_db` the signal-to-noise ratio in 2500 Hz.

### `Hashes` [@ANCHOR: ham_digital_modes_ftx_hashes]

`src/ftx/hash.rs`. Callsigns seen in received messages, so a later message that carries only a hash can be shown with the call. `c10` and `c12` are tables of 1024 and 4096 slots indexed by the 10- and 12-bit hashes, a newer call replacing an older one in the same slot. `c22` is a list of (22-bit hash, call), newest first.

### `Phase` [@ANCHOR: ham_digital_modes_hound_phase]

`src/ftx/hound.rs`. Where a Hound is in a classic Fox QSO. `Calling`: nothing has been answered yet. `ReplyPending`: the Fox called us and the report reply has been prepared but not sent. `ReplySent`: the report reply has been sent once, and the Hound waits for the Fox's RR73.

### `HoundReaction` [@ANCHOR: ham_digital_modes_hound_reaction]

`src/ftx/hound.rs`. What the Hound should do after a decode. `reply` is the report reply message and the audio frequency to send it on (the Fox's own frequency), or none when nothing is to be sent; `qso_complete` is true when the Fox confirmed with RR73, so the contact is logged and transmitting stops.

### `Hound` [@ANCHOR: ham_digital_modes_hound]

`src/ftx/hound.rs`. One Hound's side of a classic Fox QSO. `my_call` and `fox_call` are the two stations whose messages are watched for, `phase` is where the exchange stands, and `fox_freq` is the audio frequency the Fox was heard on, which the report reply uses. It holds no radio state and keys nothing.

### `Baseband` [@ANCHOR: ham_digital_modes_ftx_baseband]

`src/ftx/rx.rs`. Complex baseband samples as a vector of (real, imaginary) pairs of 32-bit floats. The shared FT8/FT4 receive engine mixes a candidate signal down to zero frequency and low-pass filters it into this form before fine synchronization and symbol detection.

### `Found` [@ANCHOR: ham_digital_modes_ftx_found]

`src/ftx/rx.rs`. A decoded signal as the shared engine found it. `text` is the message, `freq` the frequency of tone 0, `start` the sample index of the first symbol (may be negative), `sync` the sync fraction (noise is one over the number of tones), `snr_db` the ratio in 2500 Hz, and `bits` the 77 decoded message bits as handed to `finish`.

### `FrameDecode` [@ANCHOR: ham_digital_modes_jtty_frame_decode]

`src/jtty/decode.rs`. One decoded JTTY frame. `freq` is the frequency of tone 0 in Hz, `start` the start of the frame in seconds from the first sample, `sync` the fraction of sync-symbol energy in the expected tone, `atom` the decoded content, and `eom` whether it carried the end-of-message flag.

### `MessageDecode` [@ANCHOR: ham_digital_modes_jtty_message_decode]

`src/jtty/decode.rs`. One received transmission: consecutive frames on one frequency joined together. `freq` and `start` are the frequency and start time, `text` the joined text of the frames, `complete` whether the last frame carried the end-of-message flag, and `frames` how many frames were joined.

### `CallAction` [@ANCHOR: ham_digital_modes_jtty_call_action]

`src/jtty/source.rs`. What a JTTY call atom says about its callsign (specification section 4.1): `CqCall` "CQ call CQ", `Call` the call alone, `TuCq` "TU call CQ", `CallTu` "call TU", `CallAgn` "call AGN?" and `TuNowCall` "TU NOW call". The discriminants 0 to 5 are the values sent.

### `Atom` [@ANCHOR: ham_digital_modes_jtty_atom]

`src/jtty/source.rs`. One frame's worth of source text (specification section 4). `Call` has an `action` and `call`; `Num` an exchange number with `full` (prefix "599 "), `kind` and `value`; `Loc` a location `token`; `ZoneLoc3` a `zone` and `token`; `ClassSection` `count`, `class` and `section`; `NumTime` `serial` and `minute`; `Control` a phrase number; `Grid4` a locator `grid`; `Text5` five characters.

### `Layout` [@ANCHOR: ham_digital_modes_mercury_layout]

`src/mercury/psk.rs`. The frame layout both ends compute (specification section 3). `nc` is the number of carriers, `ph` the scrambling phasor per carrier and symbol, `pil` which positions are pilots, `cell` the data cell number at each position or -1, `ncell` the number of data cells, `perm` the interleaver permutation, and `st` the stagger of each carrier in samples at 8 kHz.

### `Decoded` [@ANCHOR: ham_digital_modes_mercury_psk_decoded]

`src/mercury/psk.rs`. A decoded Mercury PSK frame. `frame` is the frame bytes including the CRC; `seeded` says the CRC matched the session seed (false: the plain CRC); `raw_snr_db` is the markers' raw reading; `snr_db` the reading on the scale of the other modes (burst signal-to-noise in 3 kHz); and `at` the receiver sample at which decoding finished.

### `RivalRow` [@ANCHOR: ham_digital_modes_mercury_rival_row]

`src/mercury/session.rs`. One connect exchange heard between other stations. `used` marks the row as occupied; `accept` distinguishes an ACCEPT (called station to caller) from a CALL; `called` and `caller` identify the stations (`caller` is 0 when a CALL's callsign could not be read); `first` and `last` are when the run of frames was first and last heard.

### `ApContext` [@ANCHOR: ham_digital_modes_q65_ap_context]

`src/q65/ap.rs`. Who is calling whom, used for a priori Q65 decoding. `mycall` is the own call (one that does not pack leaves only the CQ type), `hiscall` the station being worked if known, `pileup` says bit 78 carries the copied indication and so is not forced to zero in type 3, and `cq_only` limits the attempts to the CQ type.

### `ApMask` [@ANCHOR: ham_digital_modes_q65_ap_mask]

`src/q65/ap.rs`. The known bits of the 78-bit payload (77 message bits and the spare bit). `mask[i]` says whether bit `i`, zero-based and most significant first, is known, and `bits[i]` is its value where known. The decoder forces those bits' probabilities before decoding.

### `Decoded` [@ANCHOR: ham_digital_modes_q65_decoded]

`src/q65/decode.rs`. One decoded Q65 transmission. `bits77` is the message bits, `f0_hz` the frequency of tone 0, `dt_s` the first-symbol time relative to the nominal start in seconds, `sync` the sync strength, and `copied` the pileup "copied last transmission" bit, only ever set when decoding with `Options::pileup`.

### `SearchParams` [@ANCHOR: ham_digital_modes_q65_search_params]

`src/q65/decode.rs`. Where and how to look for Q65. `period_s` is the period (15, 30, 60, 120 or 300 s), `submode` A to E (tone spacing), `f_min_hz` and `f_max_hz` the range searched for tone 0, and `dt_max_s` how far the start may be from the nominal one (which is 0.5 s for 15 and 30 s periods and 1 s for longer).

### `FadingModel` [@ANCHOR: ham_digital_modes_q65_fading_model]

`src/q65/decode.rs`. The assumed shape of a tone's spread over neighbouring frequency bins, used by the fast-fading metric for Doppler-spread paths such as EME. `Gaussian` and `Lorentzian` select the corresponding table of weights when decoding with fading paths.

### `Options` [@ANCHOR: ham_digital_modes_q65_options]

`src/q65/decode.rs`. What else to try besides the plain Q65 decode. `ap` gives the calls for a priori decoding, or none to do without it; `pileup` accepts the spare 78th bit set and reports it in `Decoded::copied` instead of treating it as an invalid message.

### `Ranked` [@ANCHOR: ham_digital_modes_q65_ranked]

`src/q65/decode.rs`. The working record of one candidate in multi-period decoding: the candidate itself, its 65 tone powers for each symbol in each period, and those powers averaged over the periods. Candidates are ranked and then decoded from the single periods and from the average.

### `Dist` [@ANCHOR: ham_digital_modes_q65_dist]

`src/q65/decode.rs`. The probabilities of the 64 possible values of one six-bit Q65 symbol, as 64 floating-point numbers. The demodulator produces one per received symbol from the tone energies, and belief propagation in the QRA decoder updates them.

### `Candidate` [@ANCHOR: ham_digital_modes_q65_candidate]

`src/q65/rx.rs`. A place in time and frequency where a Q65 transmission may be. `f0_hz` is the frequency of tone 0 (the sync tone), `start` the sample index of the first symbol (slightly negative for an early signal), and `sync` the mean power at the sync tone over the sync symbols divided by that over data symbols, minus one.

### `YsfCallsignField` [@ANCHOR: ham_digital_modes_ysf_callsign_field]

`src/ysf_dch.rs`. Which callsign a YSF data-channel text segment carries: `Destination` (who is called), `Source` (who is transmitting), `Downlink` or `Uplink` (the repeaters on the two sides). The receiver uses it to file the decoded text in the right field.

### `YsfCsd` [@ANCHOR: ham_digital_modes_ysf_csd]

`src/ysf_header.rs`. Which half of a YSF header's channel blocks is meant. `First` is the text block holding the destination and source callsigns; `Second` is the block holding the other pair, the downlink and uplink repeater callsigns of that header.
