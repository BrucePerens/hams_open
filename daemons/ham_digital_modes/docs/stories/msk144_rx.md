# MSK144 receiver (own implementation)

Each entry restates the function's doc comment and names the test that calls it and asserts on the result (anchors ADR 0090, entries ADR 0113).

- `decode` (rx.rs): Find and decode MSK144 frames in `samples` (12 kHz audio): the sync words are searched within `tol_hz` of `centre_hz` (the middle of the two tones), at every sample offset. Frames come out strongest sync first; a repeated message gives one result per frame.
  Verified by `noise_alone_decodes_nothing` in `daemons/ham_digital_modes/tests/integration/msk144_rx.rs`.
  *(Reference: `src/msk144/rx.rs` -> `[@ANCHOR: ham_digital_modes:msk144_decode]`)*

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
