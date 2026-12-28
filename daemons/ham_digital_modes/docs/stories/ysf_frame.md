# Story: Yaesu System Fusion frame layout (ham_digital_modes)

As the author of the YSF receiver, I want one frame cut into sync, FICH and channel blocks, so that the voice and header decoders each take only the part they need, whether the frame came from the modem or from a reflector packet.

A frame is 120 bytes: a 5-byte sync word (`D4 71 C9 63 4D`), the 25-byte FICH, then five 18-byte channel blocks.

### `ysf_sync_errors` [@ANCHOR: ham_digital_modes:ysf_sync_errors]

Bit differences between 5 bytes and the sync word. **Signature:** `pub fn ysf_sync_errors(bytes: &[u8; 5]) -> u32`.

### `YsfFrame` [@ANCHOR: ham_digital_modes:YsfFrame]

The FICH air bits and the five channel blocks. `parse` [@ANCHOR: ham_digital_modes:ysf_frame_parse] refuses a frame whose sync has more than 4 bit errors; `to_bytes` [@ANCHOR: ham_digital_modes:ysf_frame_to_bytes] writes the 120 bytes back with a correct sync; `fich` decodes the FICH.

*(Reference: `src/ysf_frame.rs`)*
