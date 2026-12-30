// SPDX-License-Identifier: AGPL-3.0-or-later
//! The bench-instrument protocol of the FX2LP image (device type 0x0002), host side: request codes, the GET_INFO
//! record and the `Fx2Link` seam. The wire definition is `hardware/fx2_bench/PROTOCOL.md`; this file mirrors it.

// [@ANCHOR: bench_mcp_struct_fx2_link_error]
/// Why one control transfer failed.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkError {
    /// The device answered STALL: it refused the request (bad argument, busy, a rule of the firmware).
    Stall,
    /// The transfer did not complete (unplugged, timed out, permission).
    Io(String),
}

/// One USB control endpoint with vendor requests. Production: `usb::UsbFx2` (libusb); tests: `testkit::SimFx2`.
pub trait Fx2Link {
    fn control_in(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> Result<Vec<u8>, LinkError>;
    fn control_out(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), LinkError>;
}

pub const PROTO_MAJOR: u8 = 0;
pub const DEVTYPE_STATION_IO: u16 = 0x0001;
pub const DEVTYPE_BENCH: u16 = 0x0002;

pub const REQ_GET_INFO: u8 = 0x01;
pub const REQ_PIN_CONFIG: u8 = 0x30;
pub const REQ_PIN_SET: u8 = 0x31;
pub const REQ_PIN_GET: u8 = 0x32;
pub const REQ_RELEASE_ALL: u8 = 0x33;
pub const REQ_I2C_SPEED: u8 = 0x40;
pub const REQ_I2C_WRITE: u8 = 0x41;
pub const REQ_I2C_READ: u8 = 0x42;
pub const REQ_SPI_CONFIG: u8 = 0x50;
pub const REQ_SPI_XFER: u8 = 0x51;
pub const REQ_SPI_RESULT: u8 = 0x52;
pub const REQ_CAPTURE_START: u8 = 0x60;
pub const REQ_CAPTURE_STATUS: u8 = 0x61;
pub const REQ_CAPTURE_READ: u8 = 0x62;
pub const REQ_PULSE: u8 = 0x70;
pub const REQ_PULSE_STATUS: u8 = 0x71;
pub const REQ_FREQ_START: u8 = 0x80;
pub const REQ_FREQ_RESULT: u8 = 0x81;
pub const REQ_SELF_TEST: u8 = 0x90;

/// Capability flags (GET_INFO bytes 9..13). The low six are the station image's; the rest are the bench image's.
pub const CAP_HW_TIMEOUT: u32 = 0x08;
pub const CAP_HEARTBEAT: u32 = 0x10;
pub const CAP_SAFE_ON_RESET: u32 = 0x20;
pub const CAP_I2C: u32 = 0x100;
pub const CAP_SPI: u32 = 0x200;
pub const CAP_CAPTURE: u32 = 0x400;
pub const CAP_PULSE: u32 = 0x800;
pub const CAP_FREQ: u32 = 0x1000;
pub const CAP_SELF_TEST: u32 = 0x2000;

/// The sample rates of the capture, by code (the request carries the code, never a free number).
pub const CAPTURE_RATES_HZ: &[u32] = &[
    10_000, 100_000, 500_000, 1_000_000, 2_000_000, 5_000_000, 12_000_000, 24_000_000,
];
/// The capture buffer, samples (one byte each, PB0..PB7).
pub const CAPTURE_MAX_SAMPLES: usize = 4096;
/// The most data bytes of one I2C or SPI transfer.
pub const MAX_XFER: usize = 32;

// [@ANCHOR: bench_mcp_struct_fx2_info]
/// The decoded GET_INFO record.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub major: u8,
    pub minor: u8,
    pub devtype: u16,
    pub firmware: (u8, u8, u8),
    pub board: u8,
    pub caps: u32,
    pub default_max_on_ms: u16,
    pub heartbeat_ms: u16,
    /// Port A pins the firmware may drive (bit n = PAn = pin n).
    pub drivable: u8,
}

/// Parses the record: byte 0 is its length, a host ignores bytes it does not know, an unknown major version is refused.
pub fn parse_info(b: &[u8]) -> Result<Info, String> {
    // [@ANCHOR: fx2_parse_info]
    if b.len() < 20 || b[0] as usize > b.len() || b[0] < 20 {
        return Err(format!(
            "GET_INFO record is {} bytes, too short to be ours",
            b.len()
        ));
    }
    if b[1] != PROTO_MAJOR {
        return Err(format!(
            "the device speaks protocol major {}, this driver understands {PROTO_MAJOR}",
            b[1]
        ));
    }
    Ok(Info {
        major: b[1],
        minor: b[2],
        devtype: u16::from_le_bytes([b[3], b[4]]),
        firmware: (b[5], b[6], b[7]),
        board: b[8],
        caps: u32::from_le_bytes([b[9], b[10], b[11], b[12]]),
        default_max_on_ms: u16::from_le_bytes([b[14], b[15]]),
        heartbeat_ms: u16::from_le_bytes([b[16], b[17]]),
        drivable: b[19],
    })
}

/// The bytes of a GET_INFO record for the given fields (the simulator and the tests build records with it).
#[cfg(test)]
pub fn encode_info(i: &Info) -> Vec<u8> {
    // [@ANCHOR: fx2_encode_info]
    let mut b = vec![21, i.major, i.minor];
    b.extend_from_slice(&i.devtype.to_le_bytes());
    b.extend_from_slice(&[i.firmware.0, i.firmware.1, i.firmware.2, i.board]);
    b.extend_from_slice(&i.caps.to_le_bytes());
    b.push(0);
    b.extend_from_slice(&i.default_max_on_ms.to_le_bytes());
    b.extend_from_slice(&i.heartbeat_ms.to_le_bytes());
    b.extend_from_slice(&[0x03, i.drivable, 0]);
    b
}
