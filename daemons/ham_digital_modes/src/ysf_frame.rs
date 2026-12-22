// SPDX-License-Identifier: AGPL-3.0-or-later

//! The layout of one Yaesu System Fusion frame: 120 bytes (960 bits, 480 dibits, 100 ms at 4800 symbols/s).
//!
//! | Bytes | Content |
//! |---|---|
//! | 0..5 | the 40-bit frame sync `D4 71 C9 63 4D` |
//! | 5..30 | the FICH (200 air bits, see `ysf_fich`) |
//! | 30..120 | five channel blocks of 18 bytes (144 bits each); what they hold depends on the frame information and data type |
//!
//! This is the payload of a reflector data packet (`ysf_reflector`) as well as what the C4FM modem delivers.

use crate::ysf_fich::{YsfFich, YsfFichError};

pub const YSF_FRAME_LEN: usize = 120;
pub const YSF_SYNC: [u8; 5] = [0xd4, 0x71, 0xc9, 0x63, 0x4d];
/// The most bit errors accepted in the sync word when looking for a frame.
pub const YSF_SYNC_MAX_ERRORS: u32 = 4;

/// The number of bits in which the first 5 bytes of `bytes` differ from the sync word.
// [@ANCHOR: ham_digital_modes:ysf_sync_errors]
pub fn ysf_sync_errors(bytes: &[u8; 5]) -> u32 {
    bytes
        .iter()
        .zip(YSF_SYNC)
        .map(|(a, b)| (a ^ b).count_ones())
        .sum()
}

/// One frame cut into its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:YsfFrame]
pub struct YsfFrame {
    pub fich_air: [u8; 25],
    pub blocks: [[u8; 18]; 5],
}

impl YsfFrame {
    /// Cut 120 bytes into FICH and channel blocks. `None` when the sync has more than `YSF_SYNC_MAX_ERRORS` bit errors.
    // [@ANCHOR: ham_digital_modes:ysf_frame_parse]
    pub fn parse(bytes: &[u8; YSF_FRAME_LEN]) -> Option<YsfFrame> {
        if ysf_sync_errors(bytes[..5].try_into().ok()?) > YSF_SYNC_MAX_ERRORS {
            return None;
        }
        let mut frame = YsfFrame {
            fich_air: bytes[5..30].try_into().ok()?,
            blocks: [[0; 18]; 5],
        };
        for (i, block) in frame.blocks.iter_mut().enumerate() {
            block.copy_from_slice(&bytes[30 + i * 18..48 + i * 18]);
        }
        Some(frame)
    }

    /// The 120 bytes, with a correct sync word.
    // [@ANCHOR: ham_digital_modes:ysf_frame_to_bytes]
    pub fn to_bytes(&self) -> [u8; YSF_FRAME_LEN] {
        let mut out = [0u8; YSF_FRAME_LEN];
        out[..5].copy_from_slice(&YSF_SYNC);
        out[5..30].copy_from_slice(&self.fich_air);
        for (i, block) in self.blocks.iter().enumerate() {
            out[30 + i * 18..48 + i * 18].copy_from_slice(block);
        }
        out
    }

    /// The frame's FICH.
    pub fn fich(&self) -> Result<YsfFich, YsfFichError> {
        YsfFich::decode_air(&self.fich_air)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: ham_digital_modes:ysf_sync_errors]
    #[test]
    fn sync_errors_count_bit_differences() {
        assert_eq!(ysf_sync_errors(&YSF_SYNC), 0);
        let mut s = YSF_SYNC;
        s[0] ^= 0x81;
        s[4] ^= 0x01;
        assert_eq!(ysf_sync_errors(&s), 3);
    }

    fn sample() -> [u8; YSF_FRAME_LEN] {
        let mut bytes = [0u8; YSF_FRAME_LEN];
        bytes[..5].copy_from_slice(&YSF_SYNC);
        let mut fich = YsfFich::default();
        fich.set_dgid(7);
        fich.set_frame_number(3);
        bytes[5..30].copy_from_slice(&fich.encode_air());
        for (i, b) in bytes[30..].iter_mut().enumerate() {
            *b = i as u8;
        }
        bytes
    }

    // Tests [@ANCHOR: ham_digital_modes:YsfFrame]
    // Tests [@ANCHOR: ham_digital_modes:ysf_frame_parse]
    // Tests [@ANCHOR: ham_digital_modes:ysf_frame_to_bytes]
    #[test]
    fn a_frame_splits_and_joins_back() {
        let bytes = sample();
        let frame = YsfFrame::parse(&bytes).unwrap();
        assert_eq!(frame.blocks[0][0], 0);
        assert_eq!(frame.blocks[1][0], 18);
        assert_eq!(frame.blocks[4][17], 89);
        assert_eq!(frame.to_bytes(), bytes);
        let fich = frame.fich().unwrap();
        assert_eq!((fich.dgid(), fich.frame_number()), (7, 3));
    }

    #[test]
    fn sync_with_few_errors_is_accepted_and_with_many_is_not() {
        let mut bytes = sample();
        bytes[1] ^= 0x0f;
        assert!(YsfFrame::parse(&bytes).is_some());
        bytes[2] ^= 0x01;
        assert!(YsfFrame::parse(&bytes).is_none());
    }
}
