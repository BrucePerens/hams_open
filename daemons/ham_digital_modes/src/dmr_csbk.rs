// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fields of a DMR control signalling block (CSBK, ETSI TS 102 361-2). The 12 bytes are what `dmr_burst_decode`
//! returns as `DmrPayload::Control` for a CSBK burst; the last two are its CRC, checked there.

/// What a block says, for the opcodes we name. Addresses are 24 bit DMR IDs.
// [@ANCHOR: ham_digital_modes:DmrCsbkInfo]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmrCsbkInfo {
    /// Wake a sleeping repeater.
    DownlinkActivate {
        station: u32,
        source: u32,
    },
    /// Ask a station whether it will take a private call.
    CallRequest {
        source: u32,
        target: u32,
    },
    CallAnswer {
        source: u32,
        target: u32,
        reason: u8,
    },
    /// Sent ahead of data or other blocks: how many follow, and for whom.
    Preamble {
        source: u32,
        target: u32,
        group: bool,
        data_follows: bool,
        blocks: u8,
    },
    Refused {
        source: u32,
        target: u32,
    },
    CallAlert {
        source: u32,
        target: u32,
    },
    CallAlertAck {
        source: u32,
        target: u32,
    },
    RadioCheck {
        source: u32,
        target: u32,
        request: bool,
    },
    Emergency {
        source: u32,
        group: u32,
    },
    /// An opcode whose fields we do not read.
    Other,
}

// [@ANCHOR: ham_digital_modes:DmrCsbk]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmrCsbk {
    pub last_block: bool,
    pub protected: bool,
    /// The 6 bit opcode.
    pub opcode: u8,
    /// The feature set: 0 is the standard's, others are a maker's own and their opcodes mean what that maker says.
    pub feature_set: u8,
    pub info: DmrCsbkInfo,
}

/// The fields of one block. A maker's feature set gives `Other`, since its opcodes are its own.
// [@ANCHOR: ham_digital_modes:dmr_csbk_parse]
pub fn dmr_csbk_parse(b: &[u8; 12]) -> DmrCsbk {
    let id = |at: usize| u32::from_be_bytes([0, b[at], b[at + 1], b[at + 2]]);
    let (first, second) = (id(4), id(7));
    let opcode = b[0] & 0x3f;
    let feature_set = b[1];
    // Most blocks name the target, then the source.
    let (target, source) = (first, second);
    let info = match (feature_set, opcode) {
        (0, 0x38) => DmrCsbkInfo::DownlinkActivate {
            station: first,
            source: second,
        },
        (0, 0x04) => DmrCsbkInfo::CallRequest { source, target },
        (0, 0x05) => DmrCsbkInfo::CallAnswer {
            source,
            target,
            reason: b[3],
        },
        (0, 0x3d) => DmrCsbkInfo::Preamble {
            source,
            target,
            group: b[2] & 0x40 != 0,
            data_follows: b[2] & 0x80 != 0,
            blocks: b[3],
        },
        // A refusal names its sender first.
        (0, 0x26) => DmrCsbkInfo::Refused {
            source: first,
            target: second,
        },
        (0, 0x1f) => DmrCsbkInfo::CallAlert { source, target },
        (0, 0x20) => DmrCsbkInfo::CallAlertAck { source, target },
        (0, 0x24) if b[3] == 0x80 => DmrCsbkInfo::RadioCheck {
            source,
            target,
            request: true,
        },
        // The answer to a radio check names its sender first.
        (0, 0x24) => DmrCsbkInfo::RadioCheck {
            source: first,
            target: second,
            request: false,
        },
        (0, 0x27) => DmrCsbkInfo::Emergency {
            source,
            group: target,
        },
        _ => DmrCsbkInfo::Other,
    };
    DmrCsbk {
        last_block: b[0] & 0x80 != 0,
        protected: b[0] & 0x40 != 0,
        opcode,
        feature_set,
        info,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(opcode: u8, fid: u8, two: u8, three: u8) -> [u8; 12] {
        [
            0x80 | opcode,
            fid,
            two,
            three,
            0,
            0,
            9,
            0x2f,
            0x64,
            0xd1,
            0,
            0,
        ]
    }

    // Tests [@ANCHOR: ham_digital_modes:dmr_csbk_parse]
    // Tests [@ANCHOR: ham_digital_modes:DmrCsbk]
    // Tests [@ANCHOR: ham_digital_modes:DmrCsbkInfo]
    #[test]
    fn each_opcode_gives_its_addresses_the_right_way_round() {
        let (a, b) = (9, 3_106_001);
        let info = |op, two, three| dmr_csbk_parse(&block(op, 0, two, three)).info;
        use DmrCsbkInfo as I;
        assert_eq!(
            info(0x38, 0, 0),
            I::DownlinkActivate {
                station: a,
                source: b
            }
        );
        assert_eq!(
            info(0x04, 0, 0),
            I::CallRequest {
                source: b,
                target: a
            }
        );
        assert_eq!(
            info(0x05, 0, 0x21),
            I::CallAnswer {
                source: b,
                target: a,
                reason: 0x21
            }
        );
        assert_eq!(
            info(0x3d, 0xc0, 4),
            I::Preamble {
                source: b,
                target: a,
                group: true,
                data_follows: true,
                blocks: 4
            }
        );
        assert_eq!(
            info(0x26, 0, 0),
            I::Refused {
                source: a,
                target: b
            }
        );
        assert_eq!(
            info(0x1f, 0, 0),
            I::CallAlert {
                source: b,
                target: a
            }
        );
        assert_eq!(
            info(0x20, 0, 0),
            I::CallAlertAck {
                source: b,
                target: a
            }
        );
        assert_eq!(
            info(0x24, 0, 0x80),
            I::RadioCheck {
                source: b,
                target: a,
                request: true
            }
        );
        assert_eq!(
            info(0x24, 0, 0),
            I::RadioCheck {
                source: a,
                target: b,
                request: false
            }
        );
        assert_eq!(
            info(0x27, 0, 0),
            I::Emergency {
                source: b,
                group: a
            }
        );
        assert_eq!(info(0x11, 0, 0), I::Other);
        let maker = dmr_csbk_parse(&block(0x04, 0x10, 0, 0));
        assert_eq!(
            (maker.opcode, maker.feature_set, maker.info),
            (4, 0x10, I::Other)
        );
        assert!(maker.last_block && !maker.protected);
    }
}
