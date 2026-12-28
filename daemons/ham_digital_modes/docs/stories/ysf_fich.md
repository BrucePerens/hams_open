# Story: Yaesu System Fusion FICH (ham_digital_modes)

As the author of the YSF receiver, I want the frame information header (FICH) read and written bit-exactly, so that the relay can show the DG-ID and frame position of every YSF frame and later send frames a radio accepts.

The FICH carries 32 data bits (frame information, call mode, block and frame counters, data type, DG-ID) and a CRC-16. The 48 bits are cut into four 12-bit groups, each protected by an extended Golay (24, 12) word. Up to 3 bit errors per word are corrected. The vectors in the tests were made with the open MMDVM implementation, used as a test oracle only.

### `ysf_crc16` [@ANCHOR: ham_digital_modes:ysf_crc16]

CRC-16 with polynomial 0x1021, start value 0, inverted at the end. **Signature:** `pub fn ysf_crc16(data: &[u8]) -> u16`.

### `YsfFich` [@ANCHOR: ham_digital_modes:YsfFich]

The 4 data bytes with a getter and setter per field (FI, CS, CM, BN, BT, frame number, frame total, dev, MR, VoIP, DT, DG-ID).

### `YsfFich::encode_golay` [@ANCHOR: ham_digital_modes:ysf_fich_encode_golay]

The data plus its CRC as four Golay words: 96 bits in 12 bytes, first bit first. **Signature:** `pub fn encode_golay(&self) -> [u8; 12]`.

### `YsfFich::decode_golay` [@ANCHOR: ham_digital_modes:ysf_fich_decode_golay]

Corrects each word, then checks the CRC; fails with `YsfFichError` [@ANCHOR: ham_digital_modes:YsfFichError] (`Golay` when a word had 4 errors, `Crc` when the CRC did not match). **Signature:** `pub fn decode_golay(bits: &[u8; 12]) -> Result<YsfFich, YsfFichError>`.

### `YsfFich::encode_air` [@ANCHOR: ham_digital_modes:ysf_fich_encode_air]

The 200 bits the FICH occupies in a YSF frame after the 40-bit sync: the 96 Golay bits and 4 zero bits through the rate 1/2, constraint length 5 convolutional code, then a 5 by 40 block interleave. **Signature:** `pub fn encode_air(&self) -> [u8; 25]`.

### `YsfFich::decode_air` [@ANCHOR: ham_digital_modes:ysf_fich_decode_air]

Undoes the interleave, runs a hard-decision Viterbi decoder (the code ends in state 0), then `decode_golay`. **Signature:** `pub fn decode_air(air: &[u8; 25]) -> Result<YsfFich, YsfFichError>`.

### Shared convolutional code [@ANCHOR: ham_digital_modes:ysf_conv_encode] [@ANCHOR: ham_digital_modes:ysf_viterbi_decode]

The code's encoder and Viterbi decoder are crate-internal and also used by the header frames (`ysf_header`).


### `put_bit` [@ANCHOR: ham_digital_modes:ysf_put_bit]

Set bit `i` (first bit first) of a byte array to 1 when `v` is non-zero. Verified by `air_bits_match_the_oracle` in `daemons/ham_digital_modes/src/ysf_fich.rs`.

*(Reference: `src/ysf_fich.rs`)*
