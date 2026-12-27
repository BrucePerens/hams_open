# MSK144 receiver (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `decode` (rx.rs): Find and decode MSK144 frames in `samples` (12 kHz audio): the sync words are searched within `tol_hz` of `centre_hz` (the middle of the two tones), at every sample offset. Frames come out block by block (2 s blocks), strongest sync first within a block; a repeated message gives one result per frame.
  Verified by `noise_alone_decodes_nothing` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_decode]`)*

- `decode_block` (rx.rs): `decode` for one block of audio.
  Verified by `a_long_strong_signal_does_not_hide_a_later_ping` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_decode_block]`)*

## `Decoded` [@ANCHOR: ham_digital_modes:msk144_decoded_struct]

**Purpose.** One MSK144 frame found by `decode`.

**Definition.** `pub struct Decoded` (struct) in `daemons/ham_digital_modes/src/msk144/rx.rs`.

| Field | Type | Meaning |
|---|---|---|
| `bits` | `[u8; 77]` | The 77 message bits (the FT8 message format), one per element. |
| `text` | `Option<String>` | The message text; `None` if the bits are not a valid message. |
| `start` | `usize` | Sample index of the start of the frame in the buffer. |
| `freq_hz` | `f32` | Measured centre frequency, midway between the two tones. |

**Used by.** `decode` (return value); asserted on by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
- `pulse` (rx.rs): The 12-sample half-sine pulse of the MSK shaping.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_pulse]`)*
- `sync_template` (rx.rs): The 42-sample complex waveform of a sync word: even-numbered bits on the real arm, odd on the imaginary arm, half a pulse late.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_sync_template]`)*
- `baseband` (rx.rs): Mix to baseband at `fc` and low-pass (Hann-windowed sinc, 1 kHz cut-off, zero delay).
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_baseband]`)*
- `correlate` (rx.rs): Sum over `t` of `c[at + i] * conj(t[i])`.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_correlate]`)*
- `fine_freq` (rx.rs): Best frequency error (Hz, within the span) of the baseband for a frame starting at `start`, with the coherence of the two sync words at that error.
  Verified by `tolerates_frequency_offset_and_phase` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_fine_freq]`)*
- `soft_bits` (rx.rs): Matched-filter the 864 derotated samples of a frame into 144 soft bits (positive = 1).
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_soft_bits]`)*
- `frame_soft` (rx.rs): The 144 soft bits of the frame at sample `start`, a baseband buffer whose carrier is `df` Hz off; carrier phase comes from the two sync words.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_frame_soft]`)*
- `finish` (rx.rs): Decode 144 soft bits (the sum of one or more frames): check the sync words, scale to unit spread, run belief propagation on the 128 data bits.
  Verified by `clean_round_trip_at_any_offset` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_finish]`)*
- `try_frame` (rx.rs): Decode the frame at `start`, and failing that the sum of its soft bits with those of the neighbouring frames (a meteor ping usually spans several repeats).
  Verified by `decodes_a_decaying_meteor_burst_between_noise` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_try_frame]`)*
