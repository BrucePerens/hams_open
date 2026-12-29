# Story: Yaesu System Fusion voice channels, mode 1 (ham_digital_modes)

As the author of the YSF receiver, I want the voice channel of each of a VD1 ("DN") frame's five blocks read and written, so that the vocoder gets its 49 voice bits and a transmitted frame carries them the way radios expect.

The second 9 bytes of each 18-byte block hold one AMBE+ frame as DMR protects it: word A (24 bits, Golay 24/12 of the first 12 voice bits), word B (23 bits, Golay 23/12 of the next 12 bits, whitened by a sequence seeded from A's data) and word C (25 unprotected bits), interleaved by fixed tables. Vectors come from the open MMDVM implementation, used as a test oracle only. One known difference: the oracle rejects a word whose parity bit is wrong along with correctable data bit errors (and substitutes silence); we correct it.

### `Vd1Voice` [@ANCHOR: ham_digital_modes:Vd1Voice]
The three words and the number of bit errors corrected in A and B (10 when A was unusable). `Vd1Voice::from_bits49` [@ANCHOR: ham_digital_modes:Vd1Voice_from_bits49] encodes 49 voice bits; `bits49` [@ANCHOR: ham_digital_modes:Vd1Voice_bits49] gives them back, `None` when A holds no codeword.

### `ysf_vd1_voice_read` [@ANCHOR: ham_digital_modes:ysf_vd1_voice_read]
**Signature:** `pub fn ysf_vd1_voice_read(frame: &YsfFrame, channel: usize) -> Vd1Voice`. Corrects A and B; when A cannot be corrected, or the errors are too many (A 4 or more, or A 2 or more with 6 or more in all), the silence words replace the frame.

### `ysf_vd1_voice_write` [@ANCHOR: ham_digital_modes:ysf_vd1_voice_write]
Writes a voice channel into a frame, leaving the data channel bits. **Signature:** `pub fn ysf_vd1_voice_write(frame: &mut YsfFrame, channel: usize, voice: &Vd1Voice)`.

*(Reference: `src/ysf_vd1.rs`)*

## Internal helpers

- `whitening` (ysf_vd1.rs): Gives the 24-bit sequence, seeded by the A voice data, that whitens the B word of a VD mode 1 voice channel.
  Verified by `whitening_matches_the_published_sequence_seed_rule` in the module's tests.
  *(Reference: `src/ysf_vd1.rs` -> `[@ANCHOR: ham_digital_modes:ysf_vd1_whitening]`)*
- `scatter` (ysf_vd1.rs): Writes a word, most significant bit first, into the given positions of the voice part of a block and leaves the other bits alone.
  Verified by `scatter_writes_the_word_msb_first_and_only_there` in the module's tests.
  *(Reference: `src/ysf_vd1.rs` -> `[@ANCHOR: ham_digital_modes:ysf_vd1_scatter]`)*
