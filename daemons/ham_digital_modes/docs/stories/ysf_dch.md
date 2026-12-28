# Story: Yaesu System Fusion data channels and callsign segments (ham_digital_modes)

As the author of the YSF receiver, I want the data channel of VD mode 2 and Voice FR frames read and written, and the callsigns of any frame pulled out by mode and frame number, so that the gateway can show who is calling.

VD2 frames carry 10 text bytes in the first 5 bytes of each block (whitened, CRC-16, convolutional code, 5 by 20 interleave); Voice FR frames one unwhitened 20-byte block in the first 45 channel bytes; Data FR frames use the header layout (`ysf_frame_csd`). Vectors come from the open MMDVM implementation, used as a test oracle only.

### `ysf_vd2_dch_set` [@ANCHOR: ham_digital_modes:ysf_vd2_dch_set]
**Signature:** `pub fn ysf_vd2_dch_set(frame: &mut YsfFrame, text: &[u8; 10])`. Writes the VD2 data channel.

### `ysf_vd2_dch_get` [@ANCHOR: ham_digital_modes:ysf_vd2_dch_get]
**Signature:** `pub fn ysf_vd2_dch_get(frame: &YsfFrame) -> Option<[u8; 10]>`. Viterbi-corrected; `None` when the CRC fails.

### `ysf_voice_fr_dch_set` [@ANCHOR: ham_digital_modes:ysf_voice_fr_dch_set]
**Signature:** `pub fn ysf_voice_fr_dch_set(frame: &mut YsfFrame, text: &[u8; 20])`. Writes the Voice FR data channel.

### `ysf_voice_fr_dch_get` [@ANCHOR: ham_digital_modes:ysf_voice_fr_dch_get]
**Signature:** `pub fn ysf_voice_fr_dch_get(frame: &YsfFrame) -> Option<[u8; 20]>`. `None` when the CRC fails.

### `ysf_callsign_segments` [@ANCHOR: ham_digital_modes:ysf_callsign_segments]
**Signature:** `pub fn ysf_callsign_segments(frame: &YsfFrame, fich: &YsfFich) -> Vec<(YsfCallsignField, String)>`. Header frames and Data FR frame 0: destination, source, downlink, uplink. VD1: frame 0 destination and source, frame 1 downlink and uplink. VD2: frames 0 to 3 destination, source, downlink, uplink. Other frames, Voice FR, or a failing CRC give none.

*(Reference: `src/ysf_dch.rs`)*

## Internal helpers

- `vd2_encode` (ysf_dch.rs): Turns 10 text bytes into the 25 coded bytes of the VD mode 2 data channel: whitening, CRC-16, convolutional code and interleave.
  Verified by `vd2_encode_gives_the_oracle_coded_bytes` in the module's tests.
  *(Reference: `src/ysf_dch.rs` -> `[@ANCHOR: ham_digital_modes:ysf_vd2_encode]`)*
