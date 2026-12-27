# Story: DMR checksums (ham_digital_modes)

As the author of the DMR receiver, I want the standard's CRCs as one tested module, so that the burst decoder can accept or reject headers, CSBKs and link control. Written from ETSI TS 102 361-1; the values of six inputs were checked against the open MMDVM code (compiled and run for the facts, nothing copied).

### `dmr_crc8` [@ANCHOR: ham_digital_modes:dmr_crc8]

CRC-8, polynomial 0x07, start 0. **Signature:** `pub fn dmr_crc8(data: &[u8]) -> u8`. Verified by `crc8_matches_the_open_mmdvm_code`.

### `dmr_crc_ccitt` [@ANCHOR: ham_digital_modes:dmr_crc_ccitt]

CRC-16 CCITT (0x1021, start 0, inverted result), before any mask. **Signature:** `pub fn dmr_crc_ccitt(data: &[u8]) -> u16`. Verified by `ccitt_matches_the_open_mmdvm_code`.

### `dmr_crc_ccitt_check` [@ANCHOR: ham_digital_modes:dmr_crc_ccitt_check]

True when the last two bytes of a block are the CCITT CRC of the rest XOR a mask: `DMR_CRC_MASK_PI_HEADER` 0x6969, `DMR_CRC_MASK_DATA_HEADER` 0xcccc, `DMR_CRC_MASK_CSBK` 0xa5a5, `DMR_CRC_MASK_MBC` 0xaaaa. **Signature:** `pub fn dmr_crc_ccitt_check(block: &[u8], mask: u16) -> bool`. Verified by `a_block_checks_only_with_its_own_mask`.

### `dmr_crc5` [@ANCHOR: ham_digital_modes:dmr_crc5]

The embedded link control checksum: the sum of nine bytes modulo 31. **Signature:** `pub fn dmr_crc5(lc: &[u8; 9]) -> u8`. Verified by `the_five_bit_checksum_matches_the_open_mmdvm_code`.
