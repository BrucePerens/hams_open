//! Skeleton of the DMR burst decoder (ETSI TS 102 361-1): a 264 bit burst is 98 payload bits, 10 slot type bits, a 48 bit centre
//! (sync or embedded signalling), 10 slot type bits and 98 payload bits. This takes one burst of 33 bytes (first bit most
//! significant) to its sync kind, colour code, data type and, for link control, control and data bursts, the decoded bytes.
//! Voice frames and the embedded signalling are not decoded here. Our own code written from the open standard.

use crate::dmr_crc::{
    dmr_crc_ccitt_check, DMR_CRC_MASK_CSBK, DMR_CRC_MASK_DATA_HEADER, DMR_CRC_MASK_MBC,
};
use crate::dmr_fec::{bptc_196_96_decode, dmr_slot_type_decode, DmrFecUncorrectable};
use crate::dmr_rs::{
    dmr_rs129_decode, RS129_MASK_PI_HEADER, RS129_MASK_TERMINATOR_LC, RS129_MASK_VOICE_LC_HEADER,
};
use crate::dmr_trellis::dmr_trellis34_decode;

/// The 48 bit sync patterns, with whether each carries data (true) or voice.
pub(crate) const SYNCS: [(DmrSync, u64, bool); 8] = [
    (DmrSync::BsAudio, 0x755f_d7df_75f7, false),
    (DmrSync::BsData, 0xdff5_7d75_df5d, true),
    (DmrSync::MsAudio, 0x7f7d_5dd5_7dfd, false),
    (DmrSync::MsData, 0xd5d7_f77f_d757, true),
    (DmrSync::DirectSlot1Audio, 0x5d57_7f77_57ff, false),
    (DmrSync::DirectSlot1Data, 0xf7fd_d5dd_fd55, true),
    (DmrSync::DirectSlot2Audio, 0x7dff_d5f5_5d5f, false),
    (DmrSync::DirectSlot2Data, 0xd755_7f5f_f7f5, true),
];

/// Most wrong sync bits (of 48) that still count as that sync.
const SYNC_TOLERANCE: u32 = 5;

/// Which sync pattern the centre of a burst holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrSync]
pub enum DmrSync {
    /// Base station sourced voice.
    BsAudio,
    /// Base station sourced data.
    BsData,
    /// Mobile station sourced voice.
    MsAudio,
    /// Mobile station sourced data.
    MsData,
    /// Direct mode, slot 1, voice.
    DirectSlot1Audio,
    /// Direct mode, slot 1, data.
    DirectSlot1Data,
    /// Direct mode, slot 2, voice.
    DirectSlot2Audio,
    /// Direct mode, slot 2, data.
    DirectSlot2Data,
}

/// The data type of a data burst, from its slot type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrDataType]
pub enum DmrDataType {
    PiHeader = 0,
    VoiceLcHeader = 1,
    TerminatorWithLc = 2,
    Csbk = 3,
    MbcHeader = 4,
    MbcContinuation = 5,
    DataHeader = 6,
    Rate12Data = 7,
    Rate34Data = 8,
    Idle = 9,
    Rate1Data = 10,
}

/// What the burst carries, as far as the skeleton decodes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrPayload]
pub enum DmrPayload {
    /// The nine full link control bytes of a PI header, voice LC header or terminator, and how many bytes the Reed-Solomon
    /// code corrected.
    LinkControl { lc: [u8; 9], corrected: u8 },
    /// The 12 bytes of a CSBK, MBC header or data header, and whether their CRC is right.
    Control { bytes: [u8; 12], crc_ok: bool },
    /// A rate 1/2 data block (BPTC), a data block or a multi block's continuation: its CRC is the data layer's.
    Data12([u8; 12]),
    /// A rate 3/4 (trellis) data block, and how many bits the decoder found wrong.
    Data34 { bytes: [u8; 18], corrected: u8 },
    /// A rate 1 (uncoded) data block: the 196 information bits without the 4 pad bits in their middle.
    Data1([u8; 24]),
    /// Not decoded (voice, idle, embedded signalling).
    Undecoded,
}

/// One decoded burst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrBurst]
pub struct DmrBurst {
    /// The sync pattern, if the centre holds one.
    pub sync: Option<DmrSync>,
    /// Colour code and data type of a data burst (none for voice and for bursts without sync).
    pub slot_type: Option<(u8, DmrDataType)>,
    /// The decoded payload.
    pub payload: DmrPayload,
}

fn bit(b: &[u8; 33], i: usize) -> u64 {
    (b[i / 8] >> (7 - i % 8) & 1) as u64
}

/// The sync pattern nearest the 48 centre bits, within `SYNC_TOLERANCE` wrong bits.
// [@ANCHOR: ham_digital_modes:dmr_sync_detect]
pub fn dmr_sync_detect(b: &[u8; 33]) -> Option<DmrSync> {
    let centre = (108..156).fold(0u64, |w, i| w << 1 | bit(b, i));
    SYNCS
        .iter()
        .map(|&(kind, pattern, _)| (kind, (centre ^ pattern).count_ones()))
        .filter(|&(_, d)| d <= SYNC_TOLERANCE)
        .min_by_key(|&(_, d)| d)
        .map(|(kind, _)| kind)
}

/// Decode one 33 byte burst. A burst with a data sync has its slot type decoded and its information bits decoded by data
/// type; `DmrFecUncorrectable` when the slot type or the block cannot be repaired. A burst with a voice sync or no sync
/// comes back with `DmrPayload::Undecoded`.
// [@ANCHOR: ham_digital_modes:dmr_burst_decode]
pub fn dmr_burst_decode(b: &[u8; 33]) -> Result<DmrBurst, DmrFecUncorrectable> {
    let sync = dmr_sync_detect(b);
    let is_data = sync.is_some_and(|s| SYNCS.iter().any(|&(k, _, d)| k == s && d));
    if !is_data {
        return Ok(DmrBurst {
            sync,
            slot_type: None,
            payload: DmrPayload::Undecoded,
        });
    }
    let word = (98..108)
        .chain(156..166)
        .fold(0u32, |w, i| w << 1 | bit(b, i) as u32);
    let (colour, dt) = dmr_slot_type_decode(word)?;
    let data_type = match dt {
        0 => DmrDataType::PiHeader,
        1 => DmrDataType::VoiceLcHeader,
        2 => DmrDataType::TerminatorWithLc,
        3 => DmrDataType::Csbk,
        4 => DmrDataType::MbcHeader,
        5 => DmrDataType::MbcContinuation,
        6 => DmrDataType::DataHeader,
        7 => DmrDataType::Rate12Data,
        8 => DmrDataType::Rate34Data,
        9 => DmrDataType::Idle,
        10 => DmrDataType::Rate1Data,
        _ => return Err(DmrFecUncorrectable),
    };
    let lc_mask = match data_type {
        DmrDataType::PiHeader => Some(RS129_MASK_PI_HEADER),
        DmrDataType::VoiceLcHeader => Some(RS129_MASK_VOICE_LC_HEADER),
        DmrDataType::TerminatorWithLc => Some(RS129_MASK_TERMINATOR_LC),
        _ => None,
    };
    let crc_mask = match data_type {
        DmrDataType::Csbk => Some(DMR_CRC_MASK_CSBK),
        DmrDataType::MbcHeader => Some(DMR_CRC_MASK_MBC),
        DmrDataType::DataHeader => Some(DMR_CRC_MASK_DATA_HEADER),
        _ => None,
    };
    let mut info = [0u8; 196];
    for (to, i) in info.iter_mut().zip((0..98).chain(166..264)) {
        *to = bit(b, i) as u8;
    }
    let bptc = || {
        let mut raw = [0u8; 25];
        for (n, &v) in info.iter().enumerate() {
            raw[n / 8] |= v << (7 - n % 8);
        }
        bptc_196_96_decode(&raw)
    };
    let payload = match data_type {
        DmrDataType::Rate12Data | DmrDataType::MbcContinuation => DmrPayload::Data12(bptc()?),
        DmrDataType::Rate34Data => {
            let (bytes, corrected) = dmr_trellis34_decode(&info)?;
            DmrPayload::Data34 {
                bytes,
                corrected: corrected as u8,
            }
        }
        DmrDataType::Rate1Data => {
            let mut bytes = [0u8; 24];
            for (n, &v) in info[..96].iter().chain(&info[100..]).enumerate() {
                bytes[n / 8] |= v << (7 - n % 8);
            }
            DmrPayload::Data1(bytes)
        }
        DmrDataType::Idle => DmrPayload::Undecoded,
        _ => {
            let bytes = bptc()?;
            match (lc_mask, crc_mask) {
                (Some(mask), _) => {
                    let (lc, corrected) = dmr_rs129_decode(&bytes, mask)?;
                    DmrPayload::LinkControl { lc, corrected }
                }
                (_, Some(mask)) => DmrPayload::Control {
                    bytes,
                    crc_ok: dmr_crc_ccitt_check(&bytes, mask),
                },
                _ => DmrPayload::Undecoded,
            }
        }
    };
    Ok(DmrBurst {
        sync,
        slot_type: Some((colour, data_type)),
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmr_crc::dmr_crc_ccitt;
    use crate::dmr_fec::{bptc_196_96_encode, GOLAY_20_8};
    use crate::dmr_rs::dmr_rs129_parity;

    /// The "DT Terminator with LC, empty" burst of the open MMDVM firmware (colour code 1).
    const PUBLISHED: [u8; 33] = [
        0x00, 0xCC, 0x01, 0x80, 0x01, 0x94, 0x01, 0x48, 0x08, 0xB0, 0x08, 0x80, 0x04, 0xAD, 0xFF,
        0x57, 0xD7, 0x5D, 0xF5, 0xD9, 0x65, 0x90, 0x01, 0x78, 0x00, 0xD0, 0x08, 0x40, 0x14, 0x00,
        0x0D, 0x80, 0x15,
    ];

    fn set(b: &mut [u8; 33], i: usize, v: u64) {
        let m = 0x80u8 >> (i % 8);
        if v & 1 == 1 {
            b[i / 8] |= m;
        } else {
            b[i / 8] &= !m;
        }
    }

    fn flip(b: &mut [u8; 33], i: usize) {
        b[i / 8] ^= 0x80 >> (i % 8);
    }

    /// Build a data burst: BPTC block of `bytes`, slot type, sync.
    fn build(sync: u64, colour: u8, dt: u8, bytes: &[u8; 12]) -> [u8; 33] {
        let mut b = [0u8; 33];
        let raw = bptc_196_96_encode(bytes);
        for (n, i) in (0..98).chain(166..264).enumerate() {
            set(&mut b, i, (raw[n / 8] >> (7 - n % 8) & 1) as u64);
        }
        let st = GOLAY_20_8.encode((colour as u32) << 4 | dt as u32);
        for (n, i) in (98..108).chain(156..166).enumerate() {
            set(&mut b, i, (st >> (19 - n) & 1) as u64);
        }
        for n in 0..48 {
            set(&mut b, 108 + n, sync >> (47 - n));
        }
        b
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_sync_detect]
    // Tests [@ANCHOR: ham_digital_modes:DmrSync]
    #[test]
    fn every_sync_pattern_is_found_even_with_a_few_wrong_bits() {
        for (kind, pattern, _) in SYNCS {
            let mut b = build(pattern, 1, 3, &[0; 12]);
            assert_eq!(dmr_sync_detect(&b), Some(kind));
            for n in [3usize, 20, 33, 40, 47] {
                flip(&mut b, 108 + n);
            }
            assert_eq!(dmr_sync_detect(&b), Some(kind), "5 wrong bits");
            flip(&mut b, 108);
            assert_eq!(dmr_sync_detect(&b), None, "6 wrong bits");
        }
        assert_eq!(dmr_sync_detect(&[0; 33]), None);
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_burst_decode]
    // Tests [@ANCHOR: ham_digital_modes:DmrBurst]
    // Tests [@ANCHOR: ham_digital_modes:DmrPayload]
    // Tests [@ANCHOR: ham_digital_modes:DmrDataType]
    #[test]
    fn the_published_terminator_burst_decodes_end_to_end() {
        assert_eq!(
            dmr_burst_decode(&PUBLISHED),
            Ok(DmrBurst {
                sync: Some(DmrSync::BsData),
                slot_type: Some((1, DmrDataType::TerminatorWithLc)),
                payload: DmrPayload::LinkControl {
                    lc: [0; 9],
                    corrected: 0
                },
            })
        );
    }

    #[test]
    fn link_control_bursts_carry_their_masked_parity() {
        let lc = [0x00, 0x10, 0x20, 0x00, 0x54, 0x31, 0x5a, 0x3c, 0x00];
        for (dt, mask) in [(0u8, 0x69u8), (1, 0x96), (2, 0x99)] {
            let p = dmr_rs129_parity(&lc);
            let mut bytes = [0u8; 12];
            bytes[..9].copy_from_slice(&lc);
            for i in 0..3 {
                bytes[9 + i] = p[i] ^ mask;
            }
            let mut b = build(0xd5d7_f77f_d757, 7, dt, &bytes);
            // A bad bit in the BPTC block and one in the slot type are repaired.
            b[3] ^= 0x04;
            flip(&mut b, 100);
            let got = dmr_burst_decode(&b).unwrap();
            assert_eq!(got.sync, Some(DmrSync::MsData));
            assert_eq!(got.slot_type.map(|s| s.0), Some(7));
            assert_eq!(got.payload, DmrPayload::LinkControl { lc, corrected: 0 });
        }
    }

    #[test]
    fn control_bursts_report_their_crc() {
        for (dt, mask) in [
            (3u8, DMR_CRC_MASK_CSBK),
            (4, DMR_CRC_MASK_MBC),
            (6, DMR_CRC_MASK_DATA_HEADER),
        ] {
            let mut bytes = [0u8, 0x24, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0];
            let crc = (dmr_crc_ccitt(&bytes[..10]) ^ mask).to_be_bytes();
            bytes[10..].copy_from_slice(&crc);
            let b = build(0xdff5_7d75_df5d, 1, dt, &bytes);
            let got = dmr_burst_decode(&b).unwrap();
            assert_eq!(
                got.payload,
                DmrPayload::Control {
                    bytes,
                    crc_ok: true
                }
            );
            bytes[10] ^= 1;
            let b = build(0xdff5_7d75_df5d, 1, dt, &bytes);
            assert_eq!(
                dmr_burst_decode(&b).unwrap().payload,
                DmrPayload::Control {
                    bytes,
                    crc_ok: false
                }
            );
        }
    }

    #[test]
    fn voice_and_unsynced_bursts_are_left_undecoded_and_a_ruined_block_is_refused() {
        let b = build(0x755f_d7df_75f7, 1, 3, &[0; 12]);
        let got = dmr_burst_decode(&b).unwrap();
        assert_eq!((got.sync, got.slot_type), (Some(DmrSync::BsAudio), None));
        assert_eq!(got.payload, DmrPayload::Undecoded);
        assert_eq!(dmr_burst_decode(&[0; 33]).unwrap().sync, None);
        let mut bad = build(0xdff5_7d75_df5d, 1, 3, &[0; 12]);
        for byte in &mut bad[..12] {
            *byte ^= 0x5a;
        }
        assert_eq!(dmr_burst_decode(&bad), Err(DmrFecUncorrectable));
        let idle = build(0xdff5_7d75_df5d, 1, 9, &[0; 12]);
        assert_eq!(
            dmr_burst_decode(&idle).unwrap().payload,
            DmrPayload::Undecoded
        );
    }

    /// A data burst around 196 information bits.
    fn around(data_type: u8, info: &[u8; 196]) -> [u8; 33] {
        let mut b = build(0xdff5_7d75_df5d, 1, data_type, &[0; 12]);
        for (&v, i) in info.iter().zip((0..98).chain(166..264)) {
            set(&mut b, i, u64::from(v));
        }
        b
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_burst_decode]
    #[test]
    fn the_three_data_rates_give_their_bytes() {
        let sent: [u8; 24] = std::array::from_fn(|i| (i * 37 + 5) as u8);
        let twelve: [u8; 12] = sent[..12].try_into().unwrap();
        let coded = bptc_196_96_encode(&twelve);
        let info: [u8; 196] = std::array::from_fn(|n| coded[n / 8] >> (7 - n % 8) & 1);
        for data_type in [5, 7] {
            let got = dmr_burst_decode(&around(data_type, &info)).unwrap();
            assert_eq!(got.payload, DmrPayload::Data12(twelve));
        }
        let eighteen: [u8; 18] = sent[..18].try_into().unwrap();
        let got = dmr_burst_decode(&around(
            8,
            &crate::dmr_trellis::dmr_trellis34_encode(&eighteen),
        ));
        assert_eq!(
            got.unwrap().payload,
            DmrPayload::Data34 {
                bytes: eighteen,
                corrected: 0
            }
        );
        // Rate 1: 96 bits, 4 pad bits, 96 bits.
        let info: [u8; 196] = std::array::from_fn(|n| match n {
            0..96 => sent[n / 8] >> (7 - n % 8) & 1,
            96..100 => 1,
            _ => sent[(n - 4) / 8] >> (7 - (n - 4) % 8) & 1,
        });
        let got = dmr_burst_decode(&around(10, &info)).unwrap();
        assert_eq!(got.payload, DmrPayload::Data1(sent));
    }
}
