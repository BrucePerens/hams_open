//! The checksums of DMR (ETSI TS 102 361-1): CRC-8 of the short identity fields, the 16-bit CCITT CRC of data headers, CSBKs and
//! multi-block control, and the 5-bit checksum of embedded link control. Our own code written from the open standard; no
//! third-party code is copied.

/// Mask XORed into the CRC of a privacy indicator header.
pub const DMR_CRC_MASK_PI_HEADER: u16 = 0x6969;
/// Mask XORed into the CRC of a data header.
pub const DMR_CRC_MASK_DATA_HEADER: u16 = 0xcccc;
/// Mask XORed into the CRC of a control signalling block (CSBK).
pub const DMR_CRC_MASK_CSBK: u16 = 0xa5a5;
/// Mask XORed into the CRC of a multi-block control header (MBC).
pub const DMR_CRC_MASK_MBC: u16 = 0xaaaa;

/// CRC-8 (polynomial x^8 + x^2 + x + 1, start 0, no final XOR).
// [@ANCHOR: ham_digital_modes:dmr_crc8]
pub fn dmr_crc8(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |mut crc, &b| {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                crc << 1 ^ 0x07
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// CRC-16 CCITT (polynomial 0x1021, start 0, bits most significant first) with the result inverted, before any mask.
// [@ANCHOR: ham_digital_modes:dmr_crc_ccitt]
pub fn dmr_crc_ccitt(data: &[u8]) -> u16 {
    let crc = data.iter().fold(0u16, |mut crc, &b| {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                crc << 1 ^ 0x1021
            } else {
                crc << 1
            };
        }
        crc
    });
    !crc
}

/// True when the last two bytes of `block` (high byte first) are the CCITT CRC of the bytes before them XOR `mask`.
// [@ANCHOR: ham_digital_modes:dmr_crc_ccitt_check]
pub fn dmr_crc_ccitt_check(block: &[u8], mask: u16) -> bool {
    let Some(n) = block.len().checked_sub(2) else {
        return false;
    };
    dmr_crc_ccitt(&block[..n]) ^ mask == u16::from_be_bytes([block[n], block[n + 1]])
}

/// The 5-bit checksum of embedded link control: the sum of the nine bytes modulo 31.
// [@ANCHOR: ham_digital_modes:dmr_crc5]
pub fn dmr_crc5(lc: &[u8; 9]) -> u8 {
    (lc.iter().map(|&b| b as u32).sum::<u32>() % 31) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Input bytes with the CRC-8, CCITT and (nine bytes only) 5-bit values that the open MMDVM code gives.
    const VECTORS: [(&[u8], u8, u16, Option<u8>); 6] = [
        (b"123456789", 0xf4, 0xce3c, Some(12)),
        (&[0; 9], 0x00, 0xffff, Some(0)),
        (&[0xff; 9], 0xd8, 0xd523, Some(1)),
        (&[1, 2, 3, 4, 5, 6, 7, 8, 9], 0x85, 0xdc87, Some(14)),
        (
            &[0x00, 0x10, 0x20, 0x00, 0x54, 0x31, 0x5a, 0x3c, 0x00],
            0xfa,
            0xb323,
            Some(21),
        ),
        (&[0xde, 0xad, 0xbe, 0xef], 0xca, 0x3ba8, None),
    ];

    // Tests [@ANCHOR: ham_digital_modes:dmr_crc8]
    #[test]
    fn crc8_matches_the_open_mmdvm_code() {
        for (data, crc8, _, _) in VECTORS {
            assert_eq!(dmr_crc8(data), crc8, "{data:02x?}");
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_crc_ccitt]
    #[test]
    fn ccitt_matches_the_open_mmdvm_code() {
        for (data, _, crc, _) in VECTORS {
            assert_eq!(dmr_crc_ccitt(data), crc, "{data:02x?}");
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_crc_ccitt_check]
    #[test]
    fn a_block_checks_only_with_its_own_mask() {
        for mask in [
            0,
            DMR_CRC_MASK_PI_HEADER,
            DMR_CRC_MASK_DATA_HEADER,
            DMR_CRC_MASK_CSBK,
            DMR_CRC_MASK_MBC,
        ] {
            let mut block = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10];
            let crc = (dmr_crc_ccitt(&block) ^ mask).to_be_bytes();
            block.extend(crc);
            assert!(dmr_crc_ccitt_check(&block, mask), "mask {mask:04x}");
            assert!(!dmr_crc_ccitt_check(&block, mask ^ 1));
            block[3] ^= 0x10;
            assert!(!dmr_crc_ccitt_check(&block, mask));
        }
        assert!(!dmr_crc_ccitt_check(&[1], 0));
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_crc5]
    #[test]
    fn the_five_bit_checksum_matches_the_open_mmdvm_code() {
        for (data, _, _, crc5) in VECTORS {
            if let Some(c) = crc5 {
                assert_eq!(dmr_crc5(data.try_into().unwrap()), c, "{data:02x?}");
            }
        }
    }
}
