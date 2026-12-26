# ham_psk31

BPSK31 encoder and decoder in pure Rust, with no runtime dependencies. Licensed LGPL-3.0-or-later (`COPYING.LESSER`, which
supplements the GPL in `COPYING`), so that it can be linked into programs under BSD-like licences, such as a demonstration
listening program. `ham_digital_modes` re-exports it as `ham_digital_modes::psk31`.

For receiving, feed 16-bit mono PCM to `Psk31Decoder::new(carrier_hz, sample_rate).feed(samples)`, or decode a whole
buffer with `psk31_decode_audio`. The decoder assumes a known carrier frequency and symbol timing; it does no carrier or
timing acquisition.

Stories are in `docs/stories/`.

# Internals

## PSK31 receive internals

All of these are private helpers in `src/lib.rs`. They are pure functions or small state machines with no I/O, no locks, no
threads and no hardware access, so they are safe to call from any thread; none of them keys a transmitter (the PSK31 transmit side
is `psk31_encode_bits` and the modulator, which are separate anchors). The audio they see is signed 16-bit PCM (`i16`) at a caller
chosen sample rate, and PSK31 itself runs at 31.25 baud (`PSK31_BAUD`).

## PSK31 receive internals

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

**See also:** test `varicode_matches_the_arrl_spec_sample_entries` in `src/lib.rs` (spot-checks space, `A`, `a`, NUL and DEL against the ARRL (American Radio Relay League) published values); `psk31_encode_bits`.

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

**See also:** test `feed_with_iq_decodes_identically_to_feed` in `src/lib.rs`; `psk31_decode_bits` (the batch version).
