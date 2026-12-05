# ham_digital_modes

Amateur-radio digital-mode encoders and decoders as a library crate (AGPL-3.0-or-later, except the Codec2 port, which stays LGPL-3.0-or-later): PSK31 (phase-shift keying at 31 baud, a keyboard digital mode), RTTY (radio teletype), FT8 (a weak-signal digital mode), WSPR (digital amateur-radio modes), the D-STAR header,
Codec2 1600/3200 voice frames, and the AMBE voice codec family (D-STAR, P25 and, behind the `ambe_plus_2` feature, AMBE+2 half-rate).
The hams_local_relay daemon depends on it as a pinned git dependency. `--no-default-features` builds only the fixed-point Codec2 3200
path as `no_std` (see `docs/CODEC2_NO_STD.md`); everything else needs the default `std` feature. `cargo test` runs the unit and
integration tests; `cargo test --features ambe_plus_2` also builds the gated half-rate code.

This README holds the plumbing documentation: the internal DSP (digital signal processing) steps, tables and arithmetic helpers that no operator ever calls
directly, each cited by its semantic anchor (ADR 0090). What an operator gets from each mode (encode a message to audio or bits, decode
audio to text, the frame layouts) is in the user-visible stories under `docs/stories/`:

- `psk31_text_to_audio_and_back.md`, `rtty_text_to_audio_and_back.md`, `ft8_message_codec.md`, `wspr_transmit_and_receive.md`,
  `dstar_header_framing.md`, `signal_timing_characterizer.md`
- `codec2_voice_frames.md`, `codec2_3200_and_ambe_internals.md`
- `ambe_p25_voice_frame_wire_path.md`, `ambe_dstar_and_half_rate_frame_layout.md`, `ambe_pitch_refinement.md`

# Internals

## PSK31 receive internals

All of these are private helpers in `src/psk31.rs`. They are pure functions or small state machines with no I/O, no locks, no
threads and no hardware access, so they are safe to call from any thread; none of them keys a transmitter (the PSK31 transmit side
is `psk31_encode_bits` and the modulator, which are separate anchors). The audio they see is signed 16-bit PCM (`i16`) at a caller
chosen sample rate, and PSK31 itself runs at 31.25 baud (`PSK31_BAUD`).

### `char_to_code` [@ANCHOR: char_to_code]

Looks up the Varicode codeword (the variable-length bit pattern PSK31 uses for each character) and its length for one ASCII byte.
It gives nothing for a byte of 128 or more, which is how `psk31_encode_bits` skips non-ASCII input instead of guessing a code. It is
called by the encoder only; the decoder uses the inverse lookup `code_to_char`.

| Argument | Type | Meaning |
|---|---|---|
| `c` | `u8` | The character byte; only values 0 to 127 have a Varicode entry. |

**Returns:** `Some((code, bitcount))` where `code` is the codeword as a `u16` (most significant bit sent first) and `bitcount` is its length in bits (1 to 10, at most `MAX_VARICODE_BITS`); `None` when `c >= 128`.

**Errors:** None; the `None` return is the only failure form and nothing panics (the table has exactly 128 entries).

**Special concerns:** Pure, non-blocking table lookup with no side effects. The table is `VARICODE`, a constant. It never transmits by itself.

**Signature:** `fn char_to_code(c: u8) -> Option<(u16, u8)>`

**See also:** test `varicode_matches_the_arrl_spec_sample_entries` in `src/psk31.rs` (spot-checks space, `A`, `a`, NUL and DEL against the ARRL (American Radio Relay League) published values); `psk31_encode_bits`.

### `correlate_symbol_iq` [@ANCHOR: correlate_symbol_iq]

Correlates one symbol's worth of samples against a cosine and a sine at the carrier frequency and returns the two sums (I, the
in-phase part, and Q, the quadrature part). Each sample is weighted by the same raised-cosine envelope the modulator applied, which
concentrates the estimate on the strong centre of the symbol. The carrier phase is computed from the absolute sample index of the
stream (`sample_idx_start` plus the position in the chunk), so consecutive calls stay phase-continuous. Both the whole-buffer
demodulator and the streaming decoder call it, so the constellation points shown to the operator are the numbers the bits were
decided from.

| Argument | Type | Meaning |
|---|---|---|
| `chunk` | `&[i16]` | Exactly one symbol of samples; its length is taken as the samples-per-symbol (minimum 1) for the envelope. |
| `carrier_hz` | `f64` | Audio carrier frequency in Hz. |
| `sample_rate` | `u32` | Sample rate in Hz. |
| `sample_idx_start` | `u64` | Absolute index, since the start of the stream, of the first sample in `chunk`. |

**Returns:** `(i_sum, q_sum)`, each an `f64`, with samples normalised by `i16::MAX`. The phase of the symbol is `atan2(q, i)` (done by `correlate_symbol_phase`).

**Errors:** None. An empty chunk returns `(0.0, 0.0)`.

**Special concerns:** Pure and non-blocking, cost proportional to the chunk length (one `cos`/`sin` pair per sample). It reads no state, so threads may call it freely. A caller that passes the wrong `sample_idx_start` loses phase continuity between symbols and the differential bit decision then fails.

**Signature:** `fn correlate_symbol_iq(chunk: &[i16], carrier_hz: f64, sample_rate: u32, sample_idx_start: u64) -> (f64, f64)`

**See also:** `phase_to_bit`, `Psk31Decoder::feed_with_iq`; test `full_modem_round_trips_through_synthesized_audio` (text to audio and back through this correlator).

### `phase_to_bit` [@ANCHOR: phase_to_bit]

Makes the BPSK31 (binary phase-shift keying at 31.25 baud) bit decision for one symbol. The phase change from the previous symbol,
wrapped into [-pi, pi], decides 1 when its magnitude is under pi/2 (steady carrier) and 0 otherwise (phase reversal). With no previous
symbol it returns 1, which is correct by design: every Varicode codeword starts with a 1 and the modulator starts at zero phase, so
the first transmitted symbol is always a steady carrier relative to that reference.

| Argument | Type | Meaning |
|---|---|---|
| `phase` | `f64` | This symbol's carrier phase in radians (from `atan2` of the I/Q sums). |
| `prev_phase` | `Option<f64>` | The previous symbol's phase, or `None` for the first symbol of a stream. |

**Returns:** `true` for bit 1 (steady), `false` for bit 0 (reversal).

**Errors:** None; the difference is wrapped with loops, so any finite input is accepted. A NaN phase compares false and decodes as 0.

**Special concerns:** Pure, no side effects. The decision is differential, so a constant carrier phase offset cancels and the receiver needs no absolute phase lock.

**Signature:** `fn phase_to_bit(phase: f64, prev_phase: Option<f64>) -> bool`

**See also:** `correlate_symbol_iq`; test `full_modem_round_trips_through_synthesized_audio`; the test `every_codeword_starts_with_a_one_bit` that backs the `None` case.

### `VaricodeAccumulator::push_bit` [@ANCHOR: VaricodeAccumulator::push_bit]

The streaming form of the character-boundary logic in `psk31_decode_bits`. A Varicode character ends with two consecutive zero bits
(the inter-character gap), and no codeword contains two zeros in a row. `push_bit` takes one decoded bit; on the second consecutive
zero it drops the first gap zero from the accumulator, looks the codeword up with `code_to_char`, resets, and returns the character if
it matched. Otherwise it returns nothing. A run longer than `MAX_VARICODE_BITS + 1` (11) accumulated bits is treated as noise or signal
loss and resets the accumulator, so a long run of garbage cannot grow without bound.

| Argument | Type | Meaning |
|---|---|---|
| `&mut self` | `VaricodeAccumulator` | Fields: `acc` (`u16` bits so far), `count` (`u8` bits so far), `prev_was_zero` (`bool`). Owned by one `Psk31Decoder`. |
| `bit` | `bool` | The next demodulated bit, `true` for 1. |

**Returns:** `Some(char)` when this bit completed a valid character; `None` otherwise, including when the gap closed on an unknown codeword (the bits are discarded).

**Errors:** None; unknown codewords and overlong runs are silently dropped, because live audio contains noise.

**Special concerns:** Mutates only its own three fields; non-blocking; not thread-safe (one decoder, one caller; `Psk31Decoder::feed` takes `&mut self`). The state persists across `feed()` calls, which is what lets a character straddle two audio chunks.

**Signature:** `fn push_bit(&mut self, bit: bool) -> Option<char>`

**See also:** test `feed_with_iq_decodes_identically_to_feed` in `src/psk31.rs`; `psk31_decode_bits` (the batch version).

## RTTY framing and synthesis internals

Both helpers are private to `src/rtty.rs`. RTTY here is 45.45 baud, 5-bit Baudot, with a 170 Hz shift (`RTTY_BAUD`, `RTTY_DEFAULT_SHIFT_HZ`) and a stop bit of 1.5 bit periods (`RTTY_STOP_BIT_UNITS`). They are pure and have no locks, I/O or hardware side effects; the produced audio is returned to the caller, which decides whether anything is ever transmitted.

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

These private functions in `src/rtty.rs` find character start edges by scoring a whole seven-bit frame, so noise and partial matches are rejected.
All are pure functions of the audio and the tables except `rtty_scan`, which advances a `ScanState`.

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

#### `PitchAnalysisFrame::new` [@ANCHOR: PitchAnalysisFrame::new]

Prepares everything the pitch error function needs once per frame: the 301 lowpassed samples around `center`, their energy windowed with the Annex B window, the sum of the window's fourth powers, and the autocorrelation table `r(t)` of the doubly windowed signal for integer lags 0 to 151 (Eq. 7; terms that fall outside the window vanish because the window is zero there). The three results are stored in the frame and reused for all 203 candidate periods.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[f64]` | The raw speech buffer; needs 160 samples of margin on each side of `center` (150 for the window plus 10 for the filter). |
| `center` | `usize` | Index of the frame's centre sample in `raw`. |

**Returns:** a `PitchAnalysisFrame { energy, r_table, w4_sum }`. **Errors:** panics from `lowpass_filtered_sample` if the margin is missing. **Special concerns:** public constructor, no shared state; the frame is read-only afterwards, so it can be shared across threads. The cost is about 301 * 152 multiply-adds, paid once per frame. Pure computation: no I/O, no locks, no global state, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch.rs`. **Signature:** `pub fn new(raw: &[f64], center: usize) -> Self`. **See also:** `PitchAnalysisFrame::error_function`, `PitchAnalysisFrame::r`; test `periodic_pulse_train` (`ambe/float/tia_102_baba/pitch.rs`).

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

#### `RefinementFrame::new` [@ANCHOR: RefinementFrame::new]

Computes the frame's spectrum `S_w(m)` (Eq. 29) once per frame: the 256-point DFT of the 221 speech samples around `center`, each multiplied by the pitch refinement window, for bins `m = -127..=128`. All later refinement and voicing work reads this spectrum through `sw_at`. A direct 256-point sum with a precomputed twiddle table is used, about 221 * 256 complex multiply-adds.

| Argument | Type | Meaning |
|---|---|---|
| `raw` | `&[f64]` | The raw speech buffer; needs 110 samples of margin on both sides of `center`. |
| `center` | `usize` | Index of the frame's centre sample in `raw`. |

**Returns:** a `RefinementFrame` holding the 256 complex bins. **Errors:** panics (index out of range) if `raw` lacks the 110-sample margin on either side. **Special concerns:** public constructor, no shared state; the result is read-only so it may be shared by threads. Pure computation: no I/O, no locks, no transmit side effects.

**Location:** `src/ambe/float/tia_102_baba/pitch_refinement.rs`. **Signature:** `pub fn new(raw: &[f64], center: usize) -> Self`. **See also:** `RefinementFrame::sw_at`, `refinement_error`, `voicing_measure`; test `harmonic_signal` (`ambe/float/tia_102_baba/pitch_refinement.rs`).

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
#### `NoiseState::new` [@ANCHOR: NoiseState::new]

Creates the deterministic noise generator of the unvoiced half and of the voiced phase randomisation (Eq. 117, `u(n+1) = (171 u(n) + 11213) mod 53125`, starting at `u(-105) = 3147`). It builds the generator's window of 209 values, `u(-104)..u(104)`, by stepping the recurrence 209 times.

| Argument | Type | Meaning |
|---|---|---|
| (none) | | |

**Returns:** a `NoiseState` holding the last value and the 209-value window. **Errors:** none. **Special concerns:** public constructor; the noise is deterministic, so two decoders given the same frames produce the same audio. No I/O. Not for any security purpose.

**Location:** `src/ambe/float/tia_102_baba/unvoiced_synthesis.rs`. **Signature:** `pub fn new() -> Self`. **See also:** `NoiseState::step`, `NoiseState::at`; test `advance_noise_matches_a_hand_computed_sequence_from_the_real_seed` (`ambe/float/tia_102_baba/unvoiced_synthesis.rs`).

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

`src/codec2_1600/lsp_quantiser.rs`. The ten LSP dimensions each have an evenly spaced codebook
(`start_hz + step_hz * index`), so quantising is a rounded division, not a table search. The codebooks are the
published Codec2 tables (`LSP_CB`: starts 225, 325, 500, 700, 950, 1100, 1500, 2300, 2500, 2900 Hz; steps 25, 25, 50,
100, 100, 100, 100, 100, 100, 200 Hz; 16 levels for dimensions 0 to 6, 8 for 7 and 8, 4 for 9). Every function is
pure and synchronous: no I/O, no locks, no transmitter involvement.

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

`src/codec2_1600/mod.rs`. The 1600 encoder keeps a 320-sample (40 ms) history window `sn` and processes four 10 ms
sub-frames of 80 samples per 40 ms frame. The helpers below are private to the module and run only inside
`Encoder::encode` / `EncoderFixed::encode`; they are synchronous, take no locks and do no I/O.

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

`src/codec2_3200/bits.rs`, shared by both frame formats. Bits are packed MSB-first within each byte, and any field wider
than one bit is Gray-coded; both are interoperability requirements of the Codec2 wire format.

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
`tests/codec2_3200_encoder_golden_hash.rs` pins it) so `EncoderMbe` can share it and differ only in pitch and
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

`EncoderMbe` is the 3200 bit/s encoder for hosts with a floating-point unit, and the relay's M17 (an open digital voice mode) voice encoder. It
replaces `EncoderFixed`'s pitch bin and energy/zero-crossing voicing heuristic with the multi-band-excitation analysis
every Codec2 encoder in the wild uses (Griffin and Lim, 1988, as Codec2 applies it; Codec2-mod keeps it): the windowed
speech spectrum, a harmonic-sum pitch refinement and a harmonic-fit voicing decision. Energy and line spectral pairs
come from `EncoderFixed::lpc_fields`. It is an independent implementation from the method, not a translation of the
LGPL-2.1-only C (see `LICENSING.md`). On the four Open Speech Repository sentences it agrees with the Codec2-mod C
encoder on both voicing bits in 93 to 98 percent of frames (`EncoderFixed`: 6 to 15 percent) and on the pitch index
in 62 to 65 percent (`EncoderFixed`: 25 to 31), `tests/codec2_3200_encoder_vs_reference.rs`. Cost: 47 s of speech in
62 ms on one x86-64 core (`EncoderFixed`: 29 ms; the C reference: 45 ms). Only with the `std` feature.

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

`src/codec2_3200/envelope.rs` turns eleven LPC coefficients plus a frame energy into one amplitude per
harmonic, by sampling the LPC synthesis filter's magnitude at each harmonic and applying an energy-preserving
formant-sharpening postfilter (the classic Chen and Gersho idea with `gamma = 0.5`, `beta = 0.2`). Each function has its own entry below.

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

Q23 means a signed integer holding a value times 2^23. These are the integer building blocks behind the fixed-point codec.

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

`src/codec2_3200/floating_reference/lpc.rs`. The reference LPC analysis that the live Codec2 1600 encoder also uses; each function has its own entry. `Autocorr` is `[f32; 11]` and `LpcCoeffs` is `[f32; 11]`.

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

The pitch estimator squares the speech, removes DC, low-pass filters and decimates by 5, windows, transforms
and searches the spectrum for the strongest bin in the 50 to 400 Hz range, then corrects octave errors. Constants: the analysis buffer `M_PITCH` is 320 samples, each call adds `N_SAMP` = 80 new samples (10 ms at 8 kHz), the decimation factor `NLP_DEC` is 5 (so `NDEC` = 64 decimated samples), the FFT size `PE_FFT_SIZE` is 512 and one bin is 3.125 Hz. Each function has its own entry.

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

`src/codec2_3200/quantise.rs` and `floating_reference/quantise.rs`. Pitch (`Wo`) takes 7 bits over `2*pi/160` to `2*pi/20` radians, frame energy 5 bits over -10 to 40 dB, and the ten LSPs 5 bits each. Each function has its own entry.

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

`src/codec2_3200/interp.rs`: the pitch, energy and LSPs arrive per 20 ms but synthesis runs per 10 ms, so the half-way values are interpolated. Each function has its own entry.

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

The integer port of the above, so the 16 kHz decode needs no floating point either (`no_std` with feature
`codec2_16k_bridge`). Same method in base-2 logarithms. Against the float decode of the same bitstreams (the four
OSR sentences encoded with `EncoderMbe`), the energy above 4.5 kHz differs by -0.06 to +0.02 dB on average and 0.16
to 0.32 dB frame by frame (`tests/codec2_3200_16k_fixed_vs_float.rs`); the unvoiced noise phases come from different
generators, so the waveforms are not compared. The 1600 bit/s fixed decoder keeps `synthesize_subframe_sb_fixed`.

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

`src/codec2_3200/synthesis.rs`.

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
The golden hashes in `tests/codec2_3200_encoder_golden_hash.rs` were measured before the change and still hold.
Codec2-mod made the same change in September 2026 (`W_START`/`W_END`); this is our own implementation of the idea.
Used by: `EncoderFixed::lpc_fields`, `floating_reference::Encoder::encode`.

## Codec2 3200 LPC analysis (`src/codec2_3200/lpc.rs`)

The 3200 bit/s encoder turns each windowed speech frame into ten line spectral frequencies (LSPs) in four steps:
autocorrelation, Levinson-Durbin to get linear prediction coefficients (LPCs), bandwidth expansion, and LPC-to-LSP
conversion. The decoder goes the other way with `lsp_to_lpc`. The integer path works in Q8.23 (`COEF_FRAC_BITS` = 23)
everywhere except inside the Levinson recursion, which uses Q8.40.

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

## AMBE fixed-point arithmetic primitives (`src/ambe/fixed/general/fixed_ops.rs`, `explog.rs`, `trig.rs`)

These are the integer-only building blocks of the fixed-point AMBE chain. **Q16.16** means a signed `i32` whose low 16 bits are
fractional (`real = value / 65536`). A **phase** is a wrapping `u32` where a full turn is `1 << 32`, so a quarter turn is `1 << 30`
and wrap-around is the modulo-2*pi reduction. Wide values are an `i64` with the same 16 fractional bits. None of these functions
blocks, allocates, takes a lock or panics for any input; they are pure and safe on any thread. Their tests live in
`tests/ambe_fixed_general.rs` (an integration test, so the `f64` reference values never appear inside `src/ambe/fixed`).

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

**Special concerns.** Pure, no panic, no state; same cost as the float version. Tests: `detects_every_dtmf_digit_with_the_chip_index_and_level`, `single_tone_index_and_levels_match_the_chip`, `chip_non_detections_are_reproduced_and_speech_like_frames_are_rejected`; the cross-check against the float detector is `tests/ambe_fixed_tone_detect.rs`.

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

#### OFDM data modes (`src/mercury/ofdm.rs`)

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
**Purpose.** What `Tx::demodulate` returns when it reads a frame: the frame and where and at what dial offset it was found. Plain data, owned by the caller.

| Field | Meaning |
|---|---|
| `frame` | The frame bytes: payload followed by its 2 byte CRC (already checked). |
| `start` | Sample index in the input where the known preamble was found (the band-pass delays it by half its length). |
| `offset_hz` | The dial offset estimated, in hertz. |
| `snr_db` | The packet's SNR in 3 kHz in dB (`Tx::snr3k`), what a poll's SNR code carries. |


#### `Session::call_progress` [@ANCHOR: mercury_session_call_progress]
**Purpose.** While a `CONNECT` is calling, queues the host's `BITRATE` progress line (`Host::CallBitrate`) on the first CALL and every 20 s after, as Mercury does, so a host's idle timer does not run out. The modem calls it on every tick, also while a CALL is on the air; outside the calling state it does nothing. **Input:** `now` in ms. **Output:** none (the line is taken with the other host events).

