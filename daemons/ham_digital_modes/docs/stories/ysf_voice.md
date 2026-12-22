# Story: Yaesu System Fusion voice channels, mode 2 (ham_digital_modes)

As the author of the YSF receiver, I want the voice channel of each of a frame's five blocks read and written, so that the vocoder gets its 49 voice bits and a transmitted frame carries them the way radios expect.

Each 144-bit block holds 40 data-channel bits and a 104-bit voice channel: bit-interleaved (4 by 26), whitened, 27 protected bits sent three times each (majority vote), 22 unprotected bits and a padding bit. Vectors come from the open MMDVM implementation, used as a test oracle only.

### `Vd2Voice` [@ANCHOR: ham_digital_modes:Vd2Voice]
The 104 corrected bits and the number of corrected triples; `protected_bits` (27) and `raw_bits` (22) read the two parts. `Vd2Voice::new` [@ANCHOR: ham_digital_modes:Vd2Voice_new] builds one from the two parts.

### `ysf_vd2_voice_read` [@ANCHOR: ham_digital_modes:ysf_vd2_voice_read]
**Signature:** `pub fn ysf_vd2_voice_read(frame: &YsfFrame, channel: usize) -> Vd2Voice`.

### `ysf_vd2_voice_write` [@ANCHOR: ham_digital_modes:ysf_vd2_voice_write]
Writes a voice channel into a frame, leaving the data channel bits. **Signature:** `pub fn ysf_vd2_voice_write(frame: &mut YsfFrame, channel: usize, voice: &Vd2Voice)`.

*(Reference: `src/ysf_voice.rs`)*
