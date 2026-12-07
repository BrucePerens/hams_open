# Story: FT8 messages, tones and audio (ham_digital_modes)

FT8 (a weak-signal digital mode) is a 15-second slotted mode. The operator gets message text packed into the 77-bit payload and 79 tones, a
waveform to transmit, and decoded messages with signal-to-noise and audio frequency for each. Packing,
error-correction coding and decoding are our own (`src/ftx`); ft8_lib and WSJT-X are test oracles only.

## Sending

### `encode_message` [@ANCHOR: encode_message]

`encode_message` packs a text message (for example `CQ K1ABC FN42`) and returns the 79 tone indices, each 0 to
7. It returns `None` when the text cannot be packed as a valid FT8 message (such as an invalid callsign) or
contains an interior NUL byte. It produces no audio.
*(Reference: `src/ft8.rs`)*

### `synthesize_waveform_with_pulse` [@ANCHOR: synthesize_waveform_with_pulse]

`synthesize_waveform_with_pulse` is what makes the audio behind `synthesize_waveform`. For 79 tones at 0.160 s
each it builds continuous-phase FSK: the frequency offset is the sum of one pulse per symbol (only the
current and the two adjacent symbols can contribute), the phase is that offset integrated sample by sample,
and the carrier is `cos(2*pi*base_freq*t + phase)`. The first and last 20 ms ramp the amplitude with a raised
cosine so the signal does not key with a hard edge. The result is f32 samples between -1 and 1, about 12.64 s
long. [@ANCHOR: synthesize_waveform] returns `None` for a sample rate outside 8000 to 200000 Hz, since the output size follows it. The pulse shape is a parameter so a test can compare the Gaussian pulse with an unfiltered one.
*(Reference: `src/ft8.rs`)*

## Receiving

### `to_12k` [@ANCHOR: ft8_to_12k]

`to_12k` converts the fed audio to 12 kHz for the decoder: a rate that is an integer multiple of 12000 (such as
48000) is low-pass filtered with a windowed-sinc filter (4.5 kHz cutoff) and decimated; any other rate is
linearly interpolated; 12000 passes through unchanged.
*(Reference: `src/ft8.rs`)*

### `Ft8Decoder::new` [@ANCHOR: Ft8Decoder::new]

`Ft8Decoder::new` creates a decoder for a given sample rate (12000 Hz is standard) and a frequency window
(200 to 3000 Hz is WSJT-X's default). It returns `None` for a sample rate of 0 Hz or a frequency window that is
not finite, is inverted, or goes past Nyquist.
*(Reference: `src/ft8.rs`)*

### `Ft8Decoder::new_ft4` [@ANCHOR: Ft8Decoder::new_ft4]

`Ft8Decoder::new_ft4` takes the same arguments as `new` and returns a decoder that reads FT4 (7.5 s slots) instead of FT8. `feed`,
`decode_timed` and `reset` work as for FT8, and the table of hashed calls is kept across slots the same way.
*(Reference: `src/ft8.rs`)*

### `Ft8Decoder::feed` [@ANCHOR: Ft8Decoder::feed]

`Ft8Decoder::feed` accepts audio in chunks of any size and appends it to the slot's buffer. It does not decode.

| Argument | Type | Meaning |
|---|---|---|
| `&mut self` | `Ft8Decoder` | Holds the sample rate, frequency window and the slot's audio. |
| `samples` | `&[f32]`, borrowed | Mono audio, nominally -1 to 1, at the sample rate given to `new`. |

**Returns:** nothing. **Errors:** none. **Special concerns:** it only copies the samples; the work happens in `decode`. **See also:** `Ft8Decoder::decode`, `Ft8Decoder::reset`.

*(Reference: `src/ft8.rs`)*

### `Ft8Decoder::decode` [@ANCHOR: Ft8Decoder::decode]

`Ft8Decoder::decode` is called once at the end of a slot. It decodes every signal found and returns
(message text, SNR estimate, audio frequency in Hz) for each. It does not clear the audio; `reset` does that
before the next slot.
*(Reference: `src/ft8.rs`)*

### `Ft8Decoder::decode_timed` [@ANCHOR: Ft8Decoder::decode_timed]

`Ft8Decoder::decode_timed` is `decode` with a fourth value per message: the signal's start in seconds from the
first sample fed since the last `reset` (slightly negative is possible). With audio fed from the slot boundary,
the DT that WSJT-X (a weak-signal digital-mode program) reports is this value minus 0.5 s.
*(Reference: `src/ft8.rs`)*
