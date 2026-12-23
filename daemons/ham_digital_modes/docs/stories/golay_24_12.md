# Story: extended Golay (24, 12) code (ham_digital_modes)

As the author of a mode that protects its headers with the extended Golay code (Yaesu System Fusion's FICH is the first), I want one tested encoder and decoder, so that each mode's module only maps its bits onto the code.

The code takes 12 data bits to a 24-bit word, corrects any 3 bit errors and detects 4. The word layout is systematic: bits 23..12 are the data, 11..1 the cyclic-code remainder, bit 0 the overall parity. A mode whose wire order differs maps the bits in its own module.

### `golay24_encode` [@ANCHOR: ham_digital_modes:golay24_encode]

The 24-bit word for 12 data bits (bits above 12 are ignored). **Signature:** `pub fn golay24_encode(data: u16) -> u32`.

### `golay24_decode` [@ANCHOR: ham_digital_modes:golay24_decode]

The data bits and how many bit errors were corrected, or `GolayUncorrectable` [@ANCHOR: ham_digital_modes:GolayUncorrectable] when 4 errors are detected. Bits above bit 23 of the input are ignored. **Signature:** `pub fn golay24_decode(word: u32) -> Result<(u16, u8), GolayUncorrectable>`.


### `remainder` [@ANCHOR: ham_digital_modes:golay_remainder]

The remainder of a 23-bit value on division by the generator (an 11-bit syndrome). Verified by `every_pattern_of_up_to_three_errors_is_corrected` in `daemons/ham_digital_modes/src/golay.rs`.

### `leaders` [@ANCHOR: ham_digital_modes:golay_leaders]

Error patterns (23 bits, at most 3 set) by syndrome; the code is perfect, so every syndrome has exactly one. Verified by `every_pattern_of_up_to_three_errors_is_corrected` in `daemons/ham_digital_modes/src/golay.rs`.

*(Reference: `src/golay.rs`)*

### `golay23_decode` [@ANCHOR: ham_digital_modes:golay23_decode]

The data bits and the number of bit errors corrected of a plain 23-bit Golay word (no parity bit). The code is perfect: every word decodes, up to 3 errors correctly. **Signature:** `pub fn golay23_decode(word: u32) -> (u16, u8)`.
