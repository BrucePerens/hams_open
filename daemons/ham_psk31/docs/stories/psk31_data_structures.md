# Data structures (ham_psk31)

As a developer changing this code, I want every data structure in `src/lib.rs` explained in full (ADR 0113).

## `VaricodeAccumulator` [@ANCHOR: ham_psk31:psk31_varicode_accumulator_struct]

**Purpose.** Incremental Varicode bit accumulator -- the same boundary-detection logic `psk31_decode_bits` uses, factored out so `Psk31Decoder` can feed it one bit at a time across many separate `feed()` calls instead of needing the whole bitstream up front.

**Definition.** `struct VaricodeAccumulator` (struct) in `daemons/ham_psk31/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `acc` | `u16` | The Varicode bits of the character in progress, shifted in at the bottom in arrival order. |
| `count` | `u8` | How many bits are in `acc`. |
| `prev_was_zero` | `bool` | Whether the previous bit was 0; two zeros in a row mark a character boundary in Varicode. |

## `Psk31Decoder` [@ANCHOR: ham_psk31:psk31_psk31_decoder_struct]

**Purpose.** Stateful, incremental BPSK31 demodulator for a continuous audio stream delivered across many separate calls (e.g. a live audio pipeline processing small chunks at a time, where a plain whole-buffer `psk31_decode_audio` call per chunk would incorrectly reset the carrier phase reference and Varicode bit accumulator on every single chunk boundary, corrupting anything that didn't happen to align with one). Carries symbol timing, carrier phase, and partially-accumulated Varicode bits across `feed()` calls.

**Definition.** `pub struct Psk31Decoder` (struct) in `daemons/ham_psk31/src/lib.rs`.

| Field | Type | Meaning |
|---|---|---|
| `carrier_hz` | `f64` | The carrier frequency in Hz. |
| `sample_rate` | `u32` | The audio sample rate in Hz. |
| `samples_per_symbol` | `usize` | Samples in one 31.25 baud symbol at that rate. |
| `pending_samples` | `Vec<i16>` | Audio received but not yet consumed (less than one symbol). |
| `sample_idx` | `u64` | Running sample count since the start, used to keep the carrier phase reference continuous across calls. |
| `prev_phase` | `Option<f64>` | Phase of the previous symbol (`None` before the first), for differential detection. |
| `varicode` | `VaricodeAccumulator` | The partially accumulated Varicode bits (`VaricodeAccumulator`). |

**Notes.** One per stream; `feed` takes `&mut self`.
