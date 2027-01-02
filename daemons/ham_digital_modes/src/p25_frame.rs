// SPDX-License-Identifier: AGPL-3.0-or-later

//! Project 25 Phase 1 data units as air bytes: frame sync, network identifier, status symbols, the header data unit,
//! the two logical link data units (nine IMBE voice frames each, carried as their 144 coded bits; this module does
//! not decode voice) and the simple terminator and the first block of a
//! trunking unit (TSBK). Layout and codes follow TIA-102.BAAA; bit positions are checked
//! against MMDVMHost by a test-only oracle. Packet (PDU) and terminator-with-link-control units are
//! recognised by their identifier but not decoded.

use crate::dmr_crc::dmr_crc_ccitt;
use crate::p25_fec::*;

pub const P25_SYNC: [u8; 6] = [0x55, 0x75, 0xf5, 0xff, 0x77, 0xff];
pub const P25_HDU_LEN: usize = 99;
pub const P25_LDU_LEN: usize = 216;
pub const P25_TDU_LEN: usize = 18;
/// A trunking unit of one block.
pub const P25_TSDU_LEN: usize = 45;

/// One IMBE voice frame as sent: 144 coded and interleaved bits.
// [@ANCHOR: ham_digital_modes:P25Voice]
pub type P25Voice = [u8; 18];

const NID: (usize, usize) = (48, 114);
/// Where the nine voice frames of a link data unit start (each runs 144 data bits).
const VOICE: [usize; 9] = [114, 262, 452, 640, 830, 1020, 1208, 1398, 1578];
/// Where the six blocks of four Hamming words (link control or encryption sync) start.
const SIGNALLING: [usize; 6] = [410, 600, 788, 978, 1168, 1356];
const LSD: usize = 1546;

/// Data unit identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:P25Duid]
pub enum P25Duid {
    Header = 0x0,
    Terminator = 0x3,
    Ldu1 = 0x5,
    Trunking = 0x7,
    Ldu2 = 0xa,
    Packet = 0xc,
    TerminatorLc = 0xf,
}

impl P25Duid {
    // [@ANCHOR: ham_digital_modes:p25_duid_from_code]
    pub fn from_code(code: u8) -> Option<Self> {
        use P25Duid::*;
        [
            Header,
            Terminator,
            Ldu1,
            Trunking,
            Ldu2,
            Packet,
            TerminatorLc,
        ]
        .into_iter()
        .find(|&d| d as u8 == code)
    }

    /// Bytes on the air (for the packet unit, its header block only).
    // [@ANCHOR: ham_digital_modes:p25_duid_frame_len]
    pub fn frame_len(self) -> usize {
        match self {
            P25Duid::Header => P25_HDU_LEN,
            P25Duid::Terminator => P25_TDU_LEN,
            P25Duid::Ldu1 | P25Duid::Ldu2 => P25_LDU_LEN,
            P25Duid::Trunking => P25_TSDU_LEN,
            P25Duid::Packet => 45,
            P25Duid::TerminatorLc => 54,
        }
    }
}

/// The header data unit's fields.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:P25Header]
pub struct P25Header {
    pub message_indicator: [u8; 9],
    pub manufacturer: u8,
    pub algorithm: u8,
    pub key_id: u16,
    pub talkgroup: u16,
}

/// The encryption sync of the second link data unit (algorithm 0x80 is unencrypted).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:P25EncryptionSync]
pub struct P25EncryptionSync {
    pub message_indicator: [u8; 9],
    pub algorithm: u8,
    pub key_id: u16,
}

/// The nine octets of link control for a group voice call.
// [@ANCHOR: ham_digital_modes:p25_group_call]
pub fn p25_group_call(talkgroup: u16, source: u32, emergency: bool) -> [u8; 9] {
    let [t1, t0] = talkgroup.to_be_bytes();
    let [_, s2, s1, s0] = source.to_be_bytes();
    [0, 0, u8::from(emergency) << 7, 0, t1, t0, s2, s1, s0]
}

/// The contents of a received data unit. A field is `None` when its error correction failed.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:P25Body]
pub enum P25Body {
    Header(Option<P25Header>),
    Ldu1 {
        link_control: Option<[u8; 9]>,
        voice: [P25Voice; 9],
        low_speed_data: [Option<u8>; 2],
    },
    Ldu2 {
        encryption: Option<P25EncryptionSync>,
        voice: [P25Voice; 9],
        low_speed_data: [Option<u8>; 2],
    },
    Terminator,
    /// The first trunking block; none if its CRC fails.
    Trunking(Option<P25Tsbk>),
    /// A unit this module does not decode.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:P25Frame]
pub struct P25Frame {
    /// Network access code, 12 bits.
    pub nac: u16,
    pub duid: P25Duid,
    pub body: P25Body,
}

/// A trunking signalling block (TSBK): 12 bytes on the air with their CRC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:P25Tsbk]
pub struct P25Tsbk {
    /// No further block follows in this unit.
    pub last_block: bool,
    pub protected: bool,
    /// Opcode, 6 bits.
    pub opcode: u8,
    pub manufacturer: u8,
    /// The 64 bits the opcode and manufacturer give meaning to.
    pub arguments: [u8; 8],
}

impl P25Tsbk {
    // [@ANCHOR: ham_digital_modes:p25_tsbk_bytes]
    fn to_bytes(self) -> [u8; 12] {
        let mut block = [0u8; 12];
        block[0] =
            u8::from(self.last_block) << 7 | u8::from(self.protected) << 6 | (self.opcode & 0x3f);
        block[1] = self.manufacturer;
        block[2..10].copy_from_slice(&self.arguments);
        let crc = dmr_crc_ccitt(&block[..10]);
        block[10..].copy_from_slice(&crc.to_be_bytes());
        block
    }

    // [@ANCHOR: ham_digital_modes:p25_tsbk_from_bytes]
    fn from_bytes(block: &[u8; 12]) -> Option<Self> {
        (dmr_crc_ccitt(&block[..10]).to_be_bytes() == block[10..]).then(|| P25Tsbk {
            last_block: block[0] & 0x80 != 0,
            protected: block[0] & 0x40 != 0,
            opcode: block[0] & 0x3f,
            manufacturer: block[1],
            arguments: std::array::from_fn(|i| block[2 + i]),
        })
    }
}

/// A trunking unit of one block.
// [@ANCHOR: ham_digital_modes:p25_tsbk_frame]
pub fn p25_tsbk_frame(nac: u16, block: &P25Tsbk) -> [u8; P25_TSDU_LEN] {
    let mut air = start(nac, P25Duid::Trunking);
    put(&mut air, NID.1, p25_trellis_encode(&block.to_bytes()));
    air
}

/// Whether air bit `i` belongs to a status symbol (every 36th dibit).
// [@ANCHOR: ham_digital_modes:p25_is_status]
fn is_status(i: usize) -> bool {
    i % 72 >= 70
}

/// `count` data bits (one per element) from air position `start`, stepping over status symbols.
// [@ANCHOR: ham_digital_modes:p25_get]
fn get(air: &[u8], start: usize, count: usize) -> Vec<u8> {
    (start..)
        .filter(|&i| !is_status(i))
        .take(count)
        .map(|i| (air[i / 8] >> (7 - i % 8)) & 1)
        .collect()
}

/// Write data bits from air position `start`, stepping over status symbols.
// [@ANCHOR: ham_digital_modes:p25_put]
fn put(air: &mut [u8], start: usize, bits: impl IntoIterator<Item = u8>) {
    let positions = (start..).filter(|&i| !is_status(i));
    for (bit, i) in bits.into_iter().zip(positions) {
        air[i / 8] |= bit << (7 - i % 8);
    }
}

/// The low `width` bits of `value`, most significant first.
// [@ANCHOR: ham_digital_modes:p25_bits_of]
fn bits_of(value: u64, width: usize) -> impl Iterator<Item = u8> {
    (0..width).rev().map(move |b| ((value >> b) & 1) as u8)
}

// [@ANCHOR: ham_digital_modes:p25_value_of]
fn value_of(bits: &[u8]) -> u64 {
    bits.iter().fold(0, |v, &b| (v << 1) | u64::from(b))
}

/// Octets as 6 bit symbols (the octet count must be a multiple of 3).
// [@ANCHOR: ham_digital_modes:p25_hexbits]
fn hexbits(octets: &[u8]) -> Vec<u8> {
    let bits: Vec<u8> = octets.iter().flat_map(|&o| bits_of(o.into(), 8)).collect();
    bits.chunks(6).map(|c| value_of(c) as u8).collect()
}

// [@ANCHOR: ham_digital_modes:p25_octets]
fn octets(hexbits: &[u8]) -> Vec<u8> {
    let bits: Vec<u8> = hexbits.iter().flat_map(|&h| bits_of(h.into(), 6)).collect();
    bits.chunks(8).map(|c| value_of(c) as u8).collect()
}

/// A frame holding only its sync and network identifier; status symbols are left 0 ("unknown").
// [@ANCHOR: ham_digital_modes:p25_frame_start]
fn start<const N: usize>(nac: u16, duid: P25Duid) -> [u8; N] {
    let mut air = [0u8; N];
    air[..6].copy_from_slice(&P25_SYNC);
    put(
        &mut air,
        NID.0,
        bits_of(p25_nid_encode(nac, duid as u8), 64),
    );
    air
}

// [@ANCHOR: ham_digital_modes:p25_header_frame]
pub fn p25_header_frame(nac: u16, header: &P25Header) -> [u8; P25_HDU_LEN] {
    let mut data = [0u8; 15];
    data[..9].copy_from_slice(&header.message_indicator);
    data[9] = header.manufacturer;
    data[10] = header.algorithm;
    data[11..13].copy_from_slice(&header.key_id.to_be_bytes());
    data[13..].copy_from_slice(&header.talkgroup.to_be_bytes());
    let mut air = start(nac, P25Duid::Header);
    let coded = p25_rs_encode(&hexbits(&data), 16);
    put(
        &mut air,
        NID.1,
        coded
            .iter()
            .flat_map(|&h| bits_of(p25_golay18_encode(h).into(), 18)),
    );
    air
}

/// A link data unit from its 12 or 16 signalling hexbits (already Reed-Solomon coded to 24).
// [@ANCHOR: ham_digital_modes:p25_ldu_frame]
fn ldu(
    nac: u16,
    duid: P25Duid,
    coded: &[u8],
    voice: &[P25Voice; 9],
    low_speed_data: [u8; 2],
) -> [u8; P25_LDU_LEN] {
    let mut air = start(nac, duid);
    for (&at, frame) in VOICE.iter().zip(voice) {
        put(
            &mut air,
            at,
            frame.iter().flat_map(|&o| bits_of(o.into(), 8)),
        );
    }
    for (&at, block) in SIGNALLING.iter().zip(coded.chunks(4)) {
        put(
            &mut air,
            at,
            block
                .iter()
                .flat_map(|&h| bits_of(p25_hamming_encode(h).into(), 10)),
        );
    }
    put(
        &mut air,
        LSD,
        low_speed_data
            .iter()
            .flat_map(|&d| bits_of(p25_lsd_encode(d).into(), 16)),
    );
    air
}

// [@ANCHOR: ham_digital_modes:p25_ldu1_frame]
pub fn p25_ldu1_frame(
    nac: u16,
    link_control: &[u8; 9],
    voice: &[P25Voice; 9],
    low_speed_data: [u8; 2],
) -> [u8; P25_LDU_LEN] {
    let coded = p25_rs_encode(&hexbits(link_control), 12);
    ldu(nac, P25Duid::Ldu1, &coded, voice, low_speed_data)
}

// [@ANCHOR: ham_digital_modes:p25_ldu2_frame]
pub fn p25_ldu2_frame(
    nac: u16,
    encryption: &P25EncryptionSync,
    voice: &[P25Voice; 9],
    low_speed_data: [u8; 2],
) -> [u8; P25_LDU_LEN] {
    let mut data = [0u8; 12];
    data[..9].copy_from_slice(&encryption.message_indicator);
    data[9] = encryption.algorithm;
    data[10..].copy_from_slice(&encryption.key_id.to_be_bytes());
    let coded = p25_rs_encode(&hexbits(&data), 8);
    ldu(nac, P25Duid::Ldu2, &coded, voice, low_speed_data)
}

// [@ANCHOR: ham_digital_modes:p25_terminator_frame]
pub fn p25_terminator_frame(nac: u16) -> [u8; P25_TDU_LEN] {
    start(nac, P25Duid::Terminator)
}

/// The network identifier of a frame holding at least 15 bytes: (NAC, unit), or none if it cannot be corrected.
// [@ANCHOR: ham_digital_modes:p25_read_nid]
pub fn p25_read_nid(air: &[u8]) -> Option<(u16, P25Duid)> {
    if air.len() < 15 {
        return None;
    }
    let (nac, duid, _) = p25_nid_decode(value_of(&get(air, NID.0, 64)))?;
    Some((nac, P25Duid::from_code(duid)?))
}

/// The voice frames, the 24 signalling hexbits (Hamming corrected) and the low speed data of a link data unit.
// [@ANCHOR: ham_digital_modes:p25_parse_ldu]
fn parse_ldu(air: &[u8]) -> ([P25Voice; 9], Vec<u8>, [Option<u8>; 2]) {
    let voice = VOICE.map(|at| {
        let bits = get(air, at, 144);
        std::array::from_fn(|i| value_of(&bits[8 * i..8 * i + 8]) as u8)
    });
    let coded = SIGNALLING
        .iter()
        .flat_map(|&at| {
            get(air, at, 40)
                .chunks(10)
                .map(|w| p25_hamming_decode(value_of(w) as u16))
                .collect::<Vec<_>>()
        })
        .collect();
    let lsd = get(air, LSD, 32);
    let octet = |i: usize| p25_lsd_decode(value_of(&lsd[16 * i..16 * i + 16]) as u16);
    (voice, coded, [octet(0), octet(1)])
}

/// Reed-Solomon correction, then the data symbols as octets.
// [@ANCHOR: ham_digital_modes:p25_rs_octets]
fn rs_octets(mut coded: Vec<u8>, parity: usize) -> Option<Vec<u8>> {
    p25_rs_decode(&mut coded, parity)?;
    coded.truncate(coded.len() - parity);
    Some(octets(&coded))
}

/// Parse a frame as it comes off the air, sync included. None when the network identifier cannot be corrected or
/// the frame is shorter than its unit. The sync itself is not checked (the demodulator has done that).
// [@ANCHOR: ham_digital_modes:p25_parse]
pub fn p25_parse(air: &[u8]) -> Option<P25Frame> {
    let (nac, duid) = p25_read_nid(air)?;
    if air.len() < duid.frame_len() {
        return None;
    }
    let body = match duid {
        P25Duid::Header => {
            let coded: Vec<u8> = get(air, NID.1, 648)
                .chunks(18)
                // A Golay word beyond repair becomes a zero symbol for Reed-Solomon to correct.
                .map(|w| p25_golay18_decode(value_of(w) as u32).unwrap_or(0))
                .collect();
            P25Body::Header(rs_octets(coded, 16).map(|d| P25Header {
                message_indicator: std::array::from_fn(|i| d[i]),
                manufacturer: d[9],
                algorithm: d[10],
                key_id: u16::from_be_bytes([d[11], d[12]]),
                talkgroup: u16::from_be_bytes([d[13], d[14]]),
            }))
        }
        P25Duid::Ldu1 => {
            let (voice, coded, low_speed_data) = parse_ldu(air);
            P25Body::Ldu1 {
                link_control: rs_octets(coded, 12).map(|d| std::array::from_fn(|i| d[i])),
                voice,
                low_speed_data,
            }
        }
        P25Duid::Ldu2 => {
            let (voice, coded, low_speed_data) = parse_ldu(air);
            P25Body::Ldu2 {
                encryption: rs_octets(coded, 8).map(|d| P25EncryptionSync {
                    message_indicator: std::array::from_fn(|i| d[i]),
                    algorithm: d[9],
                    key_id: u16::from_be_bytes([d[10], d[11]]),
                }),
                voice,
                low_speed_data,
            }
        }
        P25Duid::Terminator => P25Body::Terminator,
        P25Duid::Trunking => {
            let coded = get(air, NID.1, 196);
            let (block, _) = p25_trellis_decode(&std::array::from_fn(|i| coded[i]));
            P25Body::Trunking(P25Tsbk::from_bytes(&block))
        }
        _ => P25Body::Other,
    };
    Some(P25Frame { nac, duid, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(seed: u8) -> [P25Voice; 9] {
        std::array::from_fn(|f| {
            std::array::from_fn(|i| seed.wrapping_add((f * 18 + i) as u8).wrapping_mul(73))
        })
    }

    /// Flip air bit `i`.
    fn flip(air: &mut [u8], i: usize) {
        air[i / 8] ^= 0x80 >> (i % 8);
    }

    // Tests [@ANCHOR: ham_digital_modes:P25Voice]
    // Tests [@ANCHOR: ham_digital_modes:p25_header_frame]
    // Tests [@ANCHOR: ham_digital_modes:p25_parse]
    // Tests [@ANCHOR: ham_digital_modes:P25Header]
    // Tests [@ANCHOR: ham_digital_modes:P25Frame]
    // Tests [@ANCHOR: ham_digital_modes:P25Body]
    // Tests [@ANCHOR: ham_digital_modes:p25_get]
    // Tests [@ANCHOR: ham_digital_modes:p25_put]
    // Tests [@ANCHOR: ham_digital_modes:p25_is_status]
    // Tests [@ANCHOR: ham_digital_modes:p25_bits_of]
    // Tests [@ANCHOR: ham_digital_modes:p25_value_of]
    // Tests [@ANCHOR: ham_digital_modes:p25_hexbits]
    // Tests [@ANCHOR: ham_digital_modes:p25_octets]
    // Tests [@ANCHOR: ham_digital_modes:p25_rs_octets]
    // Tests [@ANCHOR: ham_digital_modes:p25_frame_start]
    #[test]
    fn a_header_comes_back_through_burst_errors() {
        let header = P25Header {
            message_indicator: [1, 2, 3, 4, 5, 6, 7, 8, 9],
            manufacturer: 0x90,
            algorithm: 0x80,
            key_id: 0x1234,
            talkgroup: 0xfffe,
        };
        let mut air = p25_header_frame(0x293, &header);
        assert_eq!(air[..6], P25_SYNC);
        // Three whole Golay words, one after another, are within Reed-Solomon's reach.
        for i in 200..250 {
            flip(&mut air, i);
        }
        let got = p25_parse(&air).unwrap();
        assert_eq!((got.nac, got.duid), (0x293, P25Duid::Header));
        assert_eq!(got.body, P25Body::Header(Some(header)));
        for i in 200..600 {
            flip(&mut air, i);
        }
        assert_ne!(p25_parse(&air).unwrap().body, P25Body::Header(Some(header)));
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_ldu1_frame]
    // Tests [@ANCHOR: ham_digital_modes:p25_ldu2_frame]
    // Tests [@ANCHOR: ham_digital_modes:p25_ldu_frame]
    // Tests [@ANCHOR: ham_digital_modes:p25_parse_ldu]
    // Tests [@ANCHOR: ham_digital_modes:p25_group_call]
    // Tests [@ANCHOR: ham_digital_modes:P25EncryptionSync]
    #[test]
    fn link_data_units_carry_voice_signalling_and_low_speed_data() {
        let lc = p25_group_call(9, 3_106_001, true);
        assert_eq!(lc, [0, 0, 0x80, 0, 0, 9, 0x2f, 0x64, 0xd1]);
        let mut air = p25_ldu1_frame(1, &lc, &voice(3), [0xab, 0xcd]);
        // One bit in each of six Hamming words.
        for i in [410, 600, 788, 978, 1168, 1356] {
            flip(&mut air, i);
        }
        assert_eq!(
            p25_parse(&air).unwrap().body,
            P25Body::Ldu1 {
                link_control: Some(lc),
                voice: voice(3),
                low_speed_data: [Some(0xab), Some(0xcd)],
            }
        );
        let es = P25EncryptionSync {
            message_indicator: [9; 9],
            algorithm: 0x84,
            key_id: 7,
        };
        let air = p25_ldu2_frame(1, &es, &voice(5), [0, 0xff]);
        assert_eq!(
            p25_parse(&air).unwrap().body,
            P25Body::Ldu2 {
                encryption: Some(es),
                voice: voice(5),
                low_speed_data: [Some(0), Some(0xff)],
            }
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_tsbk_frame]
    // Tests [@ANCHOR: ham_digital_modes:p25_tsbk_bytes]
    // Tests [@ANCHOR: ham_digital_modes:p25_tsbk_from_bytes]
    // Tests [@ANCHOR: ham_digital_modes:p25_trellis_encode]
    // Tests [@ANCHOR: ham_digital_modes:p25_trellis_decode]
    // Tests [@ANCHOR: ham_digital_modes:p25_trellis_positions]
    // Tests [@ANCHOR: ham_digital_modes:p25_trellis_points]
    // Tests [@ANCHOR: ham_digital_modes:p25_trellis_next]
    // Tests [@ANCHOR: ham_digital_modes:P25Tsbk]
    #[test]
    fn a_trunking_block_comes_back_through_bit_errors() {
        let block = P25Tsbk {
            last_block: true,
            protected: false,
            opcode: 0x1f,
            manufacturer: 0x90,
            arguments: [0, 0, 0x2f, 0x65, 0x21, 0x2f, 0x65, 0x22],
        };
        let mut air = p25_tsbk_frame(0x293, &block);
        // Every single data bit may be wrong, and so may a few spread apart.
        for i in (114..318).filter(|&i| !is_status(i)) {
            let mut one = air;
            flip(&mut one, i);
            let body = p25_parse(&one).unwrap().body;
            assert_eq!(body, P25Body::Trunking(Some(block)), "bit {i}");
        }
        for i in [120, 170, 230, 300] {
            flip(&mut air, i);
        }
        assert_eq!(
            p25_parse(&air).unwrap().body,
            P25Body::Trunking(Some(block))
        );
        // Beyond repair, the CRC refuses it.
        for i in 120..180 {
            flip(&mut air, i);
        }
        assert_eq!(p25_parse(&air).unwrap().body, P25Body::Trunking(None));
    }

    // Tests [@ANCHOR: ham_digital_modes:p25_terminator_frame]
    // Tests [@ANCHOR: ham_digital_modes:p25_read_nid]
    // Tests [@ANCHOR: ham_digital_modes:p25_duid_from_code]
    // Tests [@ANCHOR: ham_digital_modes:p25_duid_frame_len]
    // Tests [@ANCHOR: ham_digital_modes:P25Duid]
    #[test]
    fn short_junk_and_unknown_units_are_refused_or_named() {
        let air = p25_terminator_frame(0xabc);
        assert_eq!(p25_parse(&air).unwrap().body, P25Body::Terminator);
        assert_eq!(p25_read_nid(&air), Some((0xabc, P25Duid::Terminator)));
        assert_eq!(p25_parse(&air[..14]), None);
        let ldu = p25_ldu1_frame(1, &[0; 9], &voice(0), [0, 0]);
        assert_eq!(p25_parse(&ldu[..200]), None);
        assert_eq!(P25Duid::from_code(1), None);
        assert_eq!(P25Duid::from_code(0xf), Some(P25Duid::TerminatorLc));
        assert_eq!(P25Duid::TerminatorLc.frame_len(), 54);
        let trunk: [u8; 45] = start(5, P25Duid::Trunking);
        assert_eq!(p25_parse(&trunk).unwrap().body, P25Body::Trunking(None));
    }
}
