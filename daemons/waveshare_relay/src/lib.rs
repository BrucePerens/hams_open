// SPDX-License-Identifier: AGPL-3.0-or-later
//! Control of the Waveshare Modbus POE ETH Relay 30CH board over the network.
//!
//! The board is a TCP server. In its factory setting it carries Modbus RTU frames (with CRC) over the TCP
//! connection on port 4196 ("RTU over TCP"); set to "Modbus TCP" in its configuration it speaks standard Modbus TCP
//! (MBAP header, no CRC) on port 502. `Mode` selects between the two. See README.md for the protocol.

use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub mod config;

/// Number of relay channels on the board.
pub const CHANNELS: u16 = 30;
/// Coil address that switches every relay at once (function 0x05).
pub const ALL_RELAYS: u16 = 0x00FF;
/// Default TCP port of the RTU-over-TCP mode (factory setting).
pub const RTU_PORT: u16 = 4196;
/// Default TCP port of the Modbus TCP mode.
pub const TCP_PORT: u16 = 502;
/// Largest flash interval the board accepts, in units of 100 ms.
pub const FLASH_MAX_UNITS: u16 = 0x7FFF;

/// How Modbus frames are carried on the TCP connection.
// [@ANCHOR: waveshare_mode_enum]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Modbus RTU frames (unit, PDU, CRC-16) sent as-is over TCP. Factory setting, port 4196.
    Rtu,
    /// Modbus TCP: 7-byte MBAP header, no CRC. Port 502.
    Tcp,
}

impl Mode {
    /// Parses `rtu` or `tcp` (any case).
    // [@ANCHOR: waveshare_mode_parse]
    pub fn parse(text: &str) -> Option<Mode> {
        match text.to_ascii_lowercase().as_str() {
            "rtu" => Some(Mode::Rtu),
            "tcp" => Some(Mode::Tcp),
            _ => None,
        }
    }

    /// The board's default port for this mode.
    // [@ANCHOR: waveshare_mode_default_port]
    pub fn default_port(self) -> u16 {
        match self {
            Mode::Rtu => RTU_PORT,
            Mode::Tcp => TCP_PORT,
        }
    }
}

/// What a write does to a relay (the 16-bit value written with function 0x05).
// [@ANCHOR: waveshare_action_enum]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// 0xFF00: relay on (contact closed on NO).
    On,
    /// 0x0000: relay off.
    Off,
    /// 0x5500: relay toggled.
    Toggle,
}

impl Action {
    /// The value word the board expects for this action.
    // [@ANCHOR: waveshare_action_value]
    pub fn value(self) -> u16 {
        match self {
            Action::On => 0xFF00,
            Action::Off => 0x0000,
            Action::Toggle => 0x5500,
        }
    }
}

/// Which timed command: flash on (relay on for the interval, then off) or flash off (off for the interval, then on).
// [@ANCHOR: waveshare_flash_enum]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flash {
    /// Address high byte 0x02.
    On,
    /// Address high byte 0x04.
    Off,
}

/// Everything that can go wrong talking to the board.
// [@ANCHOR: waveshare_error_enum]
#[derive(Debug)]
pub enum Error {
    /// A channel outside 1..=30.
    BadChannel(u16),
    /// A flash interval that is not a multiple of 100 ms in 100..=3_276_700 ms.
    BadInterval(u64),
    /// Connecting, sending or receiving failed (includes timeouts).
    Io(std::io::Error),
    /// The board answered with a Modbus exception: (function code, exception code).
    Exception(u8, u8),
    /// The reply was malformed (bad CRC, wrong unit, function, length or echo).
    BadReply(String),
}

impl fmt::Display for Error {
    // [@ANCHOR: waveshare_error_display]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadChannel(c) => write!(f, "channel {c} is outside 1..={CHANNELS}"),
            Error::BadInterval(ms) => {
                write!(
                    f,
                    "flash interval {ms} ms must be a multiple of 100 ms from 100 to 3276700"
                )
            }
            Error::Io(e) => write!(f, "network error: {e}"),
            Error::Exception(func, code) => {
                write!(
                    f,
                    "board refused function 0x{func:02X}: Modbus exception {code} ({})",
                    exception_name(*code)
                )
            }
            Error::BadReply(why) => write!(f, "bad reply from board: {why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    // [@ANCHOR: waveshare_error_from_io]
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// The standard Modbus name of an exception code.
// [@ANCHOR: waveshare_exception_name]
pub fn exception_name(code: u8) -> &'static str {
    match code {
        1 => "illegal function",
        2 => "illegal data address",
        3 => "illegal data value",
        4 => "server failure",
        5 => "acknowledge",
        6 => "server busy",
        _ => "unknown",
    }
}

/// Modbus CRC-16 (polynomial 0xA001 reflected, initial 0xFFFF). Sent low byte first.
// [@ANCHOR: waveshare_crc16]
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// Coil address of a 1-based channel (channel 1 is address 0x0000).
// [@ANCHOR: waveshare_channel_address]
pub fn channel_address(channel: u16) -> Result<u16, Error> {
    if (1..=CHANNELS).contains(&channel) {
        Ok(channel - 1)
    } else {
        Err(Error::BadChannel(channel))
    }
}

/// Flash interval in milliseconds to the board's 100 ms units.
// [@ANCHOR: waveshare_flash_units]
pub fn flash_units(ms: u64) -> Result<u16, Error> {
    if ms == 0 || !ms.is_multiple_of(100) || ms / 100 > u64::from(FLASH_MAX_UNITS) {
        return Err(Error::BadInterval(ms));
    }
    u16::try_from(ms / 100).map_err(|_| Error::BadInterval(ms))
}

/// A Modbus PDU: function code then four big-endian bytes `a` and `b`, the shape of functions 0x01, 0x03 and 0x05.
// [@ANCHOR: waveshare_pdu]
pub fn pdu(function: u8, a: u16, b: u16) -> Vec<u8> {
    let [a_hi, a_lo] = a.to_be_bytes();
    let [b_hi, b_lo] = b.to_be_bytes();
    vec![function, a_hi, a_lo, b_hi, b_lo]
}

/// Wraps a PDU for the wire: RTU appends unit and CRC, TCP prepends the MBAP header with `transaction`.
// [@ANCHOR: waveshare_frame]
pub fn frame(mode: Mode, unit: u8, transaction: u16, pdu: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pdu.len() + 8);
    match mode {
        Mode::Rtu => {
            out.push(unit);
            out.extend_from_slice(pdu);
            let crc = crc16(&out);
            out.extend_from_slice(&crc.to_le_bytes());
        }
        Mode::Tcp => {
            out.extend_from_slice(&transaction.to_be_bytes());
            out.extend_from_slice(&[0, 0]);
            let len = u16::try_from(pdu.len() + 1).unwrap_or(u16::MAX);
            out.extend_from_slice(&len.to_be_bytes());
            out.push(unit);
            out.extend_from_slice(pdu);
        }
    }
    out
}

/// A connection to one board.
// [@ANCHOR: waveshare_relay_board_struct]
pub struct RelayBoard {
    stream: TcpStream,
    mode: Mode,
    unit: u8,
    transaction: u16,
}

impl RelayBoard {
    /// Connects to `host:port`, with `timeout` for the connect and for every read and write.
    // [@ANCHOR: waveshare_connect]
    pub fn connect(
        host: &str,
        port: u16,
        mode: Mode,
        unit: u8,
        timeout: Duration,
    ) -> Result<RelayBoard, Error> {
        let mut last = std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{host} did not resolve"),
        );
        for addr in (host, port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&addr, timeout) {
                Ok(stream) => {
                    stream.set_read_timeout(Some(timeout))?;
                    stream.set_write_timeout(Some(timeout))?;
                    stream.set_nodelay(true)?;
                    return Ok(RelayBoard {
                        stream,
                        mode,
                        unit,
                        transaction: 0,
                    });
                }
                Err(e) => last = e,
            }
        }
        Err(Error::Io(last))
    }

    /// Sends one request PDU and returns the reply PDU (function code first). A Modbus exception is an error.
    // [@ANCHOR: waveshare_transact]
    pub fn transact(&mut self, request: &[u8]) -> Result<Vec<u8>, Error> {
        let txn = self.transaction;
        self.transaction = self.transaction.wrapping_add(1);
        self.stream
            .write_all(&frame(self.mode, self.unit, txn, request))?;
        let reply = match self.mode {
            Mode::Rtu => self.read_rtu()?,
            Mode::Tcp => self.read_tcp(txn)?,
        };
        let function = *reply
            .first()
            .ok_or_else(|| Error::BadReply("empty reply".into()))?;
        let wanted = request.first().copied().unwrap_or(0);
        if function == wanted | 0x80 {
            return Err(Error::Exception(wanted, reply.get(1).copied().unwrap_or(0)));
        }
        if function != wanted {
            return Err(Error::BadReply(format!(
                "function 0x{function:02X}, expected 0x{wanted:02X}"
            )));
        }
        Ok(reply)
    }

    // [@ANCHOR: waveshare_read_exact]
    fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, Error> {
        let mut buf = vec![0; n];
        self.stream.read_exact(&mut buf)?;
        Ok(buf)
    }

    // [@ANCHOR: waveshare_read_rtu]
    fn read_rtu(&mut self) -> Result<Vec<u8>, Error> {
        let mut msg = self.read_exact(2)?;
        let function = msg[1];
        let rest = if function & 0x80 != 0 {
            1
        } else {
            match function {
                0x01..=0x04 => {
                    let count = self.read_exact(1)?;
                    msg.extend_from_slice(&count);
                    usize::from(count[0])
                }
                _ => 4,
            }
        };
        let tail = self.read_exact(rest + 2)?;
        msg.extend_from_slice(&tail);
        let body = msg.len() - 2;
        let got = u16::from_le_bytes([msg[body], msg[body + 1]]);
        if crc16(&msg[..body]) != got {
            return Err(Error::BadReply("CRC mismatch".into()));
        }
        if msg[0] != self.unit {
            return Err(Error::BadReply(format!(
                "unit {}, expected {}",
                msg[0], self.unit
            )));
        }
        Ok(msg[1..body].to_vec())
    }

    // [@ANCHOR: waveshare_read_tcp]
    fn read_tcp(&mut self, txn: u16) -> Result<Vec<u8>, Error> {
        let head = self.read_exact(7)?;
        let got_txn = u16::from_be_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_be_bytes([head[4], head[5]]));
        if head[2] != 0 || head[3] != 0 || !(2..=254).contains(&len) {
            return Err(Error::BadReply("bad MBAP header".into()));
        }
        let body = self.read_exact(len - 1)?;
        if got_txn != txn {
            return Err(Error::BadReply(format!(
                "transaction {got_txn}, expected {txn}"
            )));
        }
        if head[6] != self.unit {
            return Err(Error::BadReply(format!(
                "unit {}, expected {}",
                head[6], self.unit
            )));
        }
        Ok(body)
    }

    // [@ANCHOR: waveshare_write_single]
    fn write_single(&mut self, address: u16, value: u16) -> Result<(), Error> {
        let request = pdu(0x05, address, value);
        let reply = self.transact(&request)?;
        if reply != request {
            return Err(Error::BadReply(
                "write echo differs from the request".into(),
            ));
        }
        Ok(())
    }

    /// Reads the state of all 30 relays; index 0 is channel 1, `true` is on.
    // [@ANCHOR: waveshare_status]
    pub fn status(&mut self) -> Result<Vec<bool>, Error> {
        let reply = self.transact(&pdu(0x01, 0, CHANNELS))?;
        let bytes = usize::from(CHANNELS).div_ceil(8);
        if reply.len() != 2 + bytes || usize::from(reply[1]) != bytes {
            return Err(Error::BadReply(format!(
                "read coils returned {} bytes",
                reply.len()
            )));
        }
        Ok((0..usize::from(CHANNELS))
            .map(|i| reply[2 + i / 8] & (1 << (i % 8)) != 0)
            .collect())
    }

    /// Switches one relay (channel 1..=30).
    // [@ANCHOR: waveshare_set]
    pub fn set(&mut self, channel: u16, action: Action) -> Result<(), Error> {
        let address = channel_address(channel)?;
        self.write_single(address, action.value())
    }

    /// Switches every relay at once (address 0x00FF).
    // [@ANCHOR: waveshare_set_all]
    pub fn set_all(&mut self, action: Action) -> Result<(), Error> {
        self.write_single(ALL_RELAYS, action.value())
    }

    /// Starts a timed flash on one relay: `Flash::On` turns it on for `ms` then off; `Flash::Off` the reverse.
    // [@ANCHOR: waveshare_flash]
    pub fn flash(&mut self, channel: u16, kind: Flash, ms: u64) -> Result<(), Error> {
        let address = channel_address(channel)?;
        let units = flash_units(ms)?;
        let high = match kind {
            Flash::On => 0x0200,
            Flash::Off => 0x0400,
        };
        self.write_single(high | address, units)
    }

    /// Reads the software version register 0x8000 (0x0064 means V1.00).
    // [@ANCHOR: waveshare_version]
    pub fn version(&mut self) -> Result<u16, Error> {
        let reply = self.transact(&pdu(0x03, 0x8000, 1))?;
        if reply.len() != 4 || reply[1] != 2 {
            return Err(Error::BadReply(format!(
                "read register returned {} bytes",
                reply.len()
            )));
        }
        Ok(u16::from_be_bytes([reply[2], reply[3]]))
    }
}

#[cfg(test)]
mod tests;
