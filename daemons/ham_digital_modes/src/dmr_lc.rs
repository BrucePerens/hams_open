// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who is talking: DMR full link control, the talker alias, and the link control embedded in voice bursts B to E
//! (ETSI TS 102 361-1 and -2). No vocoder: the voice bits are not touched. Our own code; the layouts and the known
//! answer in the tests were checked against the open MMDVM host (read and run for the facts, nothing copied).

use crate::dmr_crc::dmr_crc5;
use crate::dmr_fec::{DmrFecUncorrectable, HAMMING_16_11, QR_16_7};
use crate::dmr_homebrew::{DmrData, DMR_BURST_LEN};

/// Feature set ID of the standard features; other values give the link control opcodes a maker's own meaning.
const FID_STANDARD: u8 = 0;

/// What nine bytes of full link control say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrLc]
pub enum DmrLc {
    Group {
        destination: u32,
        source: u32,
    },
    Private {
        destination: u32,
        source: u32,
    },
    /// Talker alias header (block 0) or continuation (blocks 1 to 3): seven bytes of the alias.
    Alias {
        block: u8,
        bytes: [u8; 7],
    },
    /// Anything else (GPS, a maker's feature set), by opcode.
    Other {
        flco: u8,
    },
}

// [@ANCHOR: ham_digital_modes:dmr_lc_parse]
pub fn dmr_lc_parse(lc: &[u8; 9]) -> DmrLc {
    let flco = lc[0] & 0x3f;
    let id = |at: usize| u32::from_be_bytes([0, lc[at], lc[at + 1], lc[at + 2]]);
    if lc[1] != FID_STANDARD {
        return DmrLc::Other { flco };
    }
    match flco {
        0 => DmrLc::Group {
            destination: id(3),
            source: id(6),
        },
        3 => DmrLc::Private {
            destination: id(3),
            source: id(6),
        },
        4..=7 => {
            let mut bytes = [0; 7];
            bytes.copy_from_slice(&lc[2..]);
            DmrLc::Alias {
                block: flco - 4,
                bytes,
            }
        }
        _ => DmrLc::Other { flco },
    }
}

/// Collects the talker alias header and continuation blocks of one call.
#[derive(Debug, Clone, Default)]
// [@ANCHOR: ham_digital_modes:DmrTalkerAlias]
pub struct DmrTalkerAlias {
    blocks: [Option<[u8; 7]>; 4],
}

impl DmrTalkerAlias {
    /// Adds a block; the alias once every block its length needs has arrived. The header byte holds the format
    /// (7 bit, ISO 8859-1, UTF-8, UTF-16BE) in bits 7-6 and the length in characters in bits 5-1.
    // [@ANCHOR: ham_digital_modes:DmrTalkerAlias_add]
    pub fn add(&mut self, block: u8, bytes: [u8; 7]) -> Option<String> {
        *self.blocks.get_mut(block as usize)? = Some(bytes);
        let header = self.blocks[0]?;
        let (format, length) = (header[0] >> 6, (header[0] >> 1 & 31) as usize);
        let data: Vec<u8> = self.blocks.iter().map_while(|b| *b).flatten().collect();
        let text = match format {
            0 => {
                // Seven bit characters, packed from bit 0 of the header byte on.
                if length == 0 || 7 + 7 * length > 8 * data.len() {
                    return None;
                }
                (0..length)
                    .map(|c| {
                        (7 + 7 * c..14 + 7 * c)
                            .fold(0u8, |v, i| v << 1 | (data[i / 8] >> (7 - i % 8) & 1))
                            as char
                    })
                    .collect::<String>()
            }
            1 => data
                .get(1..1 + length)?
                .iter()
                .map(|&b| b as char)
                .collect(),
            // The UTF-8 length counts characters, not bytes.
            2 => {
                let valid = match std::str::from_utf8(&data[1..]) {
                    Ok(s) => s,
                    Err(e) => std::str::from_utf8(&data[1..1 + e.valid_up_to()]).ok()?,
                };
                let s: String = valid.chars().take(length).collect();
                if s.chars().count() < length {
                    return None;
                }
                s
            }
            _ => {
                let units = data.get(1..1 + 2 * length)?;
                let units = units.chunks(2).map(|p| u16::from_be_bytes([p[0], p[1]]));
                char::decode_utf16(units)
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect()
            }
        };
        let text = text.trim_end_matches(['\0', ' ']);
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        (!text.is_empty()).then_some(text)
    }
}

/// The embedded signalling of a voice burst B to F.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrEmb]
pub struct DmrEmb {
    pub colour: u8,
    pub privacy: bool,
    /// Link control start/stop: 0 single fragment, 1 first, 2 last, 3 continuation.
    pub lcss: u8,
    /// The 32 bits between the two EMB halves (a quarter of an embedded LC).
    pub fragment: u32,
}

/// The EMB and fragment of a voice burst: bits 108-115 and 148-155 are the QR (16,7) EMB, 116-147 the fragment.
// [@ANCHOR: ham_digital_modes:dmr_emb_decode]
pub fn dmr_emb_decode(b: &[u8; DMR_BURST_LEN]) -> Result<DmrEmb, DmrFecUncorrectable> {
    let bits = |from: usize, to: usize| {
        (from..to).fold(0u32, |w, i| w << 1 | (b[i / 8] >> (7 - i % 8) & 1) as u32)
    };
    let d = QR_16_7.decode(bits(108, 116) << 8 | bits(148, 156))?;
    Ok(DmrEmb {
        colour: (d >> 3) as u8,
        privacy: d & 4 != 0,
        lcss: (d & 3) as u8,
        fragment: bits(116, 148),
    })
}

/// Assembles the four fragments of an embedded LC and checks it.
#[derive(Debug, Clone, Default)]
// [@ANCHOR: ham_digital_modes:DmrEmbeddedLc]
pub struct DmrEmbeddedLc {
    fragments: Vec<u32>,
}

impl DmrEmbeddedLc {
    /// Adds the fragment of one burst. `Some` after the last fragment of a complete set of four. A fragment out
    /// of order drops the set.
    // [@ANCHOR: ham_digital_modes:DmrEmbeddedLc_add]
    pub fn add(&mut self, lcss: u8, fragment: u32) -> Option<Result<[u8; 9], DmrFecUncorrectable>> {
        match (lcss, self.fragments.len()) {
            (1, _) => self.fragments = vec![fragment],
            (3, 1 | 2) => self.fragments.push(fragment),
            (2, 3) => {
                self.fragments.push(fragment);
                let done = decode_embedded(&std::mem::take(&mut self.fragments));
                return Some(done);
            }
            _ => self.fragments.clear(),
        }
        None
    }
}

/// 128 bits sent down the columns of eight rows of 16: seven Hamming (16,11,4) rows and a row of column parity.
/// The rows carry 11, 11, 10, 10, 10, 10, 10 link control bits; the five rows of 10 end in one checksum bit each.
// [@ANCHOR: ham_digital_modes:decode_embedded]
fn decode_embedded(fragments: &[u32]) -> Result<[u8; 9], DmrFecUncorrectable> {
    let mut rows = [0u32; 8];
    for n in 0..128 {
        rows[n % 8] = rows[n % 8] << 1 | (fragments[n / 32] >> (31 - n % 32) & 1);
    }
    let mut data = [0u32; 7];
    for (d, &row) in data.iter_mut().zip(&rows) {
        *d = HAMMING_16_11.decode(row)?.0;
    }
    // The column parity, over the rows as repaired.
    let parity = data.iter().fold(0, |p, &d| p ^ HAMMING_16_11.encode(d));
    if parity != rows[7] {
        return Err(DmrFecUncorrectable);
    }
    let mut lc = [0u8; 9];
    let mut checksum = 0;
    let mut n = 0;
    for (r, &d) in data.iter().enumerate() {
        let take = if r < 2 { 11 } else { 10 };
        for i in 0..take {
            lc[n / 8] |= ((d >> (10 - i) & 1) as u8) << (7 - n % 8);
            n += 1;
        }
        if r >= 2 {
            checksum = checksum << 1 | (d & 1) as u8;
        }
    }
    if checksum != dmr_crc5(&lc) {
        return Err(DmrFecUncorrectable);
    }
    Ok(lc)
}

/// Something learned about the call on a time slot.
#[derive(Debug, Clone, PartialEq, Eq)]
// [@ANCHOR: ham_digital_modes:DmrCallEvent]
pub enum DmrCallEvent {
    /// A new stream: who is calling whom, from the master's header fields.
    Caller {
        slot2: bool,
        private: bool,
        source: u32,
        destination: u32,
    },
    /// The talker alias sent in the voice bursts; reported once, and again only if it changes.
    TalkerAlias { slot2: bool, alias: String },
}

// [@ANCHOR: ham_digital_modes_dmr_slot_call]
#[derive(Debug, Clone, Default)]
struct SlotCall {
    stream: Option<u32>,
    embedded: DmrEmbeddedLc,
    alias: DmrTalkerAlias,
    told: Option<String>,
}

/// Follows the calls on both time slots of a master link.
#[derive(Debug, Clone, Default)]
// [@ANCHOR: ham_digital_modes:DmrCalls]
pub struct DmrCalls {
    slots: [SlotCall; 2],
}

impl DmrCalls {
    // [@ANCHOR: ham_digital_modes:DmrCalls_on_data]
    pub fn on_data(&mut self, d: &DmrData) -> Vec<DmrCallEvent> {
        let mut events = Vec::new();
        let slot2 = d.slot2();
        let call = &mut self.slots[slot2 as usize];
        if call.stream != Some(d.stream_id) {
            *call = SlotCall {
                stream: Some(d.stream_id),
                ..SlotCall::default()
            };
            events.push(DmrCallEvent::Caller {
                slot2,
                private: d.private_call(),
                source: d.source,
                destination: d.destination,
            });
        }
        // Frame type 0 is voice bursts B to F, the ones with embedded signalling.
        if d.flags >> 4 & 3 != 0 {
            return events;
        }
        let Ok(emb) = dmr_emb_decode(&d.burst) else {
            return events;
        };
        let Some(Ok(lc)) = call.embedded.add(emb.lcss, emb.fragment) else {
            return events;
        };
        let DmrLc::Alias { block, bytes } = dmr_lc_parse(&lc) else {
            return events;
        };
        if let Some(alias) = call.alias.add(block, bytes) {
            if call.told.as_ref() != Some(&alias) {
                call.told = Some(alias.clone());
                events.push(DmrCallEvent::TalkerAlias { slot2, alias });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LC: [u8; 9] = [0, 0, 0, 0x00, 0x0c, 0x1c, 0x31, 0x2c, 0x7a];

    /// Bytes 13 to 19 of voice bursts B to E as the MMDVM host encodes `LC` with colour code 1.
    const CENTRES: [[u8; 7]; 4] = [
        [0x01, 0x30, 0x00, 0x90, 0x90, 0xf9, 0x10],
        [0x01, 0x71, 0x21, 0x20, 0x60, 0x07, 0x40],
        [0x01, 0x70, 0xf0, 0xc0, 0xf1, 0x27, 0x40],
        [0x01, 0x51, 0x80, 0x51, 0xb1, 0x10, 0x70],
    ];

    fn burst(centre: [u8; 7]) -> [u8; DMR_BURST_LEN] {
        let mut b = [0; DMR_BURST_LEN];
        b[13..20].copy_from_slice(&centre);
        b
    }

    /// The test's own encoder, so that other link control can be put into bursts.
    fn encode(lc: &[u8; 9]) -> [(u8, u32); 4] {
        let bit = |i: usize| (lc[i / 8] >> (7 - i % 8) & 1) as u32;
        let (mut rows, mut n) = ([0u32; 8], 0);
        for r in 0..7 {
            let take = if r < 2 { 11 } else { 10 };
            let mut d = (n..n + take).fold(0, |w, i| w << 1 | bit(i));
            n += take;
            if r >= 2 {
                d = d << 1 | (dmr_crc5(lc) >> (6 - r) & 1) as u32;
            }
            rows[r] = HAMMING_16_11.encode(d);
            rows[7] ^= rows[r];
        }
        let mut f = [0u32; 4];
        for n in 0..128 {
            f[n / 32] = f[n / 32] << 1 | (rows[n % 8] >> (15 - n / 8) & 1);
        }
        [(1, f[0]), (3, f[1]), (3, f[2]), (2, f[3])]
    }

    fn voice(stream_id: u32, flags: u8, lcss: u8, fragment: u32) -> DmrData {
        let mut b = [0; DMR_BURST_LEN];
        let emb = QR_16_7.encode((1 << 3 | lcss) as u32);
        let centre = (emb as u64 >> 8) << 40 | (fragment as u64) << 8 | (emb as u64 & 0xff);
        for i in 0..48 {
            b[(108 + i) / 8] |= ((centre >> (47 - i) & 1) as u8) << (7 - (108 + i) % 8);
        }
        DmrData {
            seq: 0,
            source: 0x312c7a,
            destination: 3100,
            repeater: 1,
            flags,
            stream_id,
            burst: b,
        }
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrLc]
    // Tests [@ANCHOR: ham_digital_modes:dmr_lc_parse]
    // Tests [@ANCHOR: ham_digital_modes:DmrEmb]
    // Tests [@ANCHOR: ham_digital_modes:dmr_emb_decode]
    // Tests [@ANCHOR: ham_digital_modes:DmrEmbeddedLc]
    // Tests [@ANCHOR: ham_digital_modes:decode_embedded]
    #[test]
    fn an_embedded_lc_from_the_mmdvm_encoder_decodes() {
        let mut lc = DmrEmbeddedLc::default();
        let mut out = None;
        for c in CENTRES {
            let emb = dmr_emb_decode(&burst(c)).unwrap();
            assert_eq!(emb.colour, 1);
            out = lc.add(emb.lcss, emb.fragment);
        }
        assert_eq!(out, Some(Ok(LC)));
        assert_eq!(
            dmr_lc_parse(&LC),
            DmrLc::Group {
                destination: 3100,
                source: 0x312c7a
            }
        );
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrEmbeddedLc_add]
    #[test]
    fn one_wrong_bit_is_repaired_and_damage_or_disorder_is_not_accepted() {
        let run = |parts: &[(u8, u32)]| {
            let mut lc = DmrEmbeddedLc::default();
            parts.iter().filter_map(|&(s, f)| lc.add(s, f)).last()
        };
        let good = encode(&LC);
        let mut one = good;
        one[2].1 ^= 1 << 7;
        assert_eq!(run(&one), Some(Ok(LC)));
        let mut bad = good;
        bad[1].1 ^= 0xffff_0000;
        assert_eq!(run(&bad), Some(Err(DmrFecUncorrectable)));
        assert_eq!(run(&[good[0], good[1], good[3]]), None);
        assert_eq!(run(&[good[1], good[2], good[3]]), None);
    }

    fn assemble(data: &[u8], blocks: usize) -> Option<String> {
        let mut alias = DmrTalkerAlias::default();
        let mut out = None;
        for n in (0..blocks).rev() {
            let mut bytes = [0; 7];
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = data.get(7 * n + i).copied().unwrap_or(0);
            }
            out = alias.add(n as u8, bytes);
        }
        out
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrTalkerAlias]
    // Tests [@ANCHOR: ham_digital_modes:DmrTalkerAlias_add]
    #[test]
    fn the_talker_alias_formats_decode_once_all_their_blocks_are_in() {
        let text = "K6BP Bruce Perens";
        let mut iso = vec![0x40 | (text.len() as u8) << 1];
        iso.extend_from_slice(text.as_bytes());
        assert_eq!(assemble(&iso, 3).as_deref(), Some(text));
        assert_eq!(assemble(&iso, 2), None);

        let mut seven = vec![0u8; 21];
        seven[0] = (text.len() as u8) << 1;
        for (i, c) in text.bytes().enumerate() {
            for k in 0..7 {
                let at = 7 + 7 * i + k;
                seven[at / 8] |= (c >> (6 - k) & 1) << (7 - at % 8);
            }
        }
        assert_eq!(assemble(&seven, 3).as_deref(), Some(text));

        let mut utf8 = vec![0x80 | 4 << 1];
        utf8.extend_from_slice("Jürg".as_bytes());
        assert_eq!(assemble(&utf8, 1).as_deref(), Some("Jürg"));
        let utf16 = [0xc0 | 2 << 1, 0, b'H', 0, b'i'];
        assert_eq!(assemble(&utf16, 1).as_deref(), Some("Hi"));
    }

    // Tests [@ANCHOR: ham_digital_modes:DmrCallEvent]
    // Tests [@ANCHOR: ham_digital_modes:DmrCalls]
    // Tests [@ANCHOR: ham_digital_modes:DmrCalls_on_data]
    #[test]
    fn a_stream_reports_its_caller_and_then_its_talker_alias() {
        let mut calls = DmrCalls::default();
        let lc = [4, 0, 0x40 | 4 << 1, b'K', b'6', b'B', b'P', 0, 0];
        let mut events = Vec::new();
        for _ in 0..2 {
            for (lcss, f) in encode(&lc) {
                events.extend(calls.on_data(&voice(9, 0x80, lcss, f)));
            }
        }
        assert_eq!(
            events,
            [
                DmrCallEvent::Caller {
                    slot2: true,
                    private: false,
                    source: 0x312c7a,
                    destination: 3100
                },
                DmrCallEvent::TalkerAlias {
                    slot2: true,
                    alias: "K6BP".into()
                },
            ]
        );
        assert!(matches!(
            calls.on_data(&voice(10, 0x80, 0, 0))[..],
            [DmrCallEvent::Caller { .. }]
        ));
    }
}
