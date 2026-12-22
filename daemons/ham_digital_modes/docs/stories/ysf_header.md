# Story: Yaesu System Fusion header callsigns (ham_digital_modes)

As the author of the YSF receiver, I want the callsigns of a header frame read and written, so that the console can show who is transmitting and to whom.

A header frame holds two 20-byte text blocks across its five channel blocks (the first 9 bytes of each channel block for the first block, the last 9 for the second). The first block is the destination and source callsign, 10 characters each; the second is the downlink and uplink. Each block is whitened, CRC-protected, convolutionally coded and interleaved. The convolutional code is shared with the FICH [@ANCHOR: ham_digital_modes:ysf_conv_encode] [@ANCHOR: ham_digital_modes:ysf_viterbi_decode]. Vectors come from the open MMDVM implementation, used as a test oracle only.

### `ysf_csd_encode` [@ANCHOR: ham_digital_modes:ysf_csd_encode]
20 text bytes to 45 coded bytes. **Signature:** `pub fn ysf_csd_encode(text: &[u8; 20]) -> [u8; 45]`.

### `ysf_csd_decode` [@ANCHOR: ham_digital_modes:ysf_csd_decode]
45 coded bytes to the 20 text bytes, `None` when the CRC fails after error correction. **Signature:** `pub fn ysf_csd_decode(coded: &[u8; 45]) -> Option<[u8; 20]>`.

### `ysf_frame_set_csd` [@ANCHOR: ham_digital_modes:ysf_frame_set_csd]
Writes a text block into a frame's channel blocks. **Signature:** `pub fn ysf_frame_set_csd(frame: &mut YsfFrame, which: YsfCsd, text: &[u8; 20])`.

### `ysf_frame_csd` [@ANCHOR: ham_digital_modes:ysf_frame_csd]
Reads a text block out of a frame. **Signature:** `pub fn ysf_frame_csd(frame: &YsfFrame, which: YsfCsd) -> Option<[u8; 20]>`.

### `ysf_callsign_text` [@ANCHOR: ham_digital_modes:ysf_callsign_text]
Printable text of 10 callsign bytes with the padding removed. **Signature:** `pub fn ysf_callsign_text(bytes: &[u8]) -> String`.


### `YsfCsd::offset` [@ANCHOR: ham_digital_modes:ysf_csd_offset]

The byte offset of the first or second text block within the channel data. Verified by `header_frames_match_the_oracle` in `daemons/ham_digital_modes/src/ysf_header.rs`.

*(Reference: `src/ysf_header.rs`)*
