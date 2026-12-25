// SPDX-License-Identifier: AGPL-3.0-or-later
//! SEPLOS BMS protocol 2.0 framing.
//!
//! SEPLOS calls this "Modbus-ASCII", but it is not: frames start with `~`, not `:`, and the layout is
//! entirely different. It is an ASCII-hex protocol carried over RS-485.
//!
//! Frame: `~` VER(2) ADR(2) DEV(2) CID2(2) LENGTH(4) INFO(LENID) CHKSUM(4) `\r`.
//! LENGTH is a 12-bit INFO length in its low bits and a 4-bit length checksum in its high bits.

use std::io::{Read, Write};

/// Command (CID2) that requests telemetry (`TELEMETRY_GET`).
pub const CMD_TELEMETRY_GET: u8 = 0x42;
/// Device code for a battery (CID1).
pub const DEVICE_BATTERY: u8 = 0x46;
/// Protocol version 2.0 as sent on the wire.
pub const PROTOCOL_VERSION: u8 = 0x20;

// [@ANCHOR: seplos_rs_type_protocol_error]
/// Why a frame could not be exchanged or understood.
#[derive(Debug)]
pub enum ProtocolError {
    /// The serial port failed or timed out.
    Io(std::io::Error),
    /// The reply did not begin with `~`.
    BadStart,
    /// A non-hexadecimal character appeared where hex was required.
    NotHex,
    /// The reply's major protocol version is not 2.
    UnsupportedVersion(u8),
    /// The 4-bit checksum inside the LENGTH field is wrong.
    BadLengthChecksum,
    /// The overall frame checksum is wrong.
    BadChecksum,
    /// The BMS returned a non-zero response code.
    Response(u8),
    /// The reply's INFO field is too short for what was asked.
    Truncated,
}

impl std::fmt::Display for ProtocolError {
    // [@ANCHOR: seplos_rs_protocol_error_display]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "serial I/O: {e}"),
            Self::BadStart => write!(f, "reply did not start with '~'"),
            Self::NotHex => write!(f, "non-hexadecimal character in reply"),
            Self::UnsupportedVersion(v) => write!(f, "SEPLOS protocol {v:#04x} is not supported"),
            Self::BadLengthChecksum => write!(f, "length checksum mismatch"),
            Self::BadChecksum => write!(f, "frame checksum mismatch"),
            Self::Response(r) => write!(f, "BMS returned response code {r:#04x}"),
            Self::Truncated => write!(f, "reply info field is too short"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<std::io::Error> for ProtocolError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn push_hex2(out: &mut Vec<u8>, v: u8) {
    out.push(HEX[usize::from(v >> 4)]);
    out.push(HEX[usize::from(v & 0xf)]);
}

fn push_hex4(out: &mut Vec<u8>, v: u16) {
    push_hex2(out, (v >> 8) as u8);
    push_hex2(out, (v & 0xff) as u8);
}

// [@ANCHOR: seplos_rs_hex_digit]
fn hex_digit(c: u8) -> Result<u8, ProtocolError> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(ProtocolError::NotHex),
    }
}

/// Decode two ASCII-hex characters.
pub fn hex2(s: &[u8]) -> Result<u8, ProtocolError> {
    let (Some(&a), Some(&b)) = (s.first(), s.get(1)) else {
        return Err(ProtocolError::Truncated);
    };
    Ok((hex_digit(a)? << 4) | hex_digit(b)?)
}

// [@ANCHOR: seplos_rs_hex4]
/// Decode four ASCII-hex characters.
pub fn hex4(s: &[u8]) -> Result<u16, ProtocolError> {
    let hi = hex2(s.get(..2).ok_or(ProtocolError::Truncated)?)?;
    let lo = hex2(s.get(2..4).ok_or(ProtocolError::Truncated)?)?;
    Ok((u16::from(hi) << 8) | u16::from(lo))
}

/// The 4-bit checksum placed in the top of the LENGTH field, already shifted into position.
pub fn length_checksum(len: u16) -> u16 {
    let sum = ((len >> 8) & 0xf) + ((len >> 4) & 0xf) + (len & 0xf);
    ((!(sum & 0xf)).wrapping_add(1) & 0xf) << 12
}

/// The 16-bit frame checksum over the ASCII characters from VER through the end of INFO.
pub fn frame_checksum(data: &[u8]) -> u16 {
    let sum: u32 = data.iter().map(|&b| u32::from(b)).sum();
    ((!sum) & 0xffff).wrapping_add(1) as u16
}

// [@ANCHOR: seplos_rs_encode_request]
/// Build a request frame. `info` must already be ASCII.
pub fn encode_request(address: u8, command: u8, info: &[u8]) -> Vec<u8> {
    let len = (info.len() as u16) & 0x0fff;
    let mut body = Vec::with_capacity(info.len() + 12);
    push_hex2(&mut body, PROTOCOL_VERSION);
    push_hex2(&mut body, address);
    push_hex2(&mut body, DEVICE_BATTERY);
    push_hex2(&mut body, command);
    push_hex4(&mut body, length_checksum(len) | len);
    body.extend_from_slice(info);
    let sum = frame_checksum(&body);
    let mut frame = Vec::with_capacity(body.len() + 6);
    frame.push(b'~');
    frame.extend_from_slice(&body);
    push_hex4(&mut frame, sum);
    frame.push(b'\r');
    frame
}

// [@ANCHOR: seplos_rs_decode_reply]
/// Validate a complete reply frame (including `~` and `\r`) and return its INFO bytes.
pub fn decode_reply(frame: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    if frame.first() != Some(&b'~') {
        return Err(ProtocolError::BadStart);
    }
    let body = frame.get(1..).ok_or(ProtocolError::Truncated)?;
    let version = hex2(body.get(0..2).ok_or(ProtocolError::Truncated)?)?;
    if !(0x20..=0x2f).contains(&version) {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    let response = hex2(body.get(6..8).ok_or(ProtocolError::Truncated)?)?;
    let length = hex4(body.get(8..12).ok_or(ProtocolError::Truncated)?)?;
    if length_checksum(length & 0x0fff) != (length & 0xf000) {
        return Err(ProtocolError::BadLengthChecksum);
    }
    let info_len = usize::from(length & 0x0fff);
    let info = body
        .get(12..12 + info_len)
        .ok_or(ProtocolError::Truncated)?;
    let sent = hex4(
        body.get(12 + info_len..16 + info_len)
            .ok_or(ProtocolError::Truncated)?,
    )?;
    if sent != frame_checksum(body.get(..12 + info_len).ok_or(ProtocolError::Truncated)?) {
        return Err(ProtocolError::BadChecksum);
    }
    if response != 0 {
        return Err(ProtocolError::Response(response));
    }
    if !info.iter().all(u8::is_ascii_hexdigit) {
        return Err(ProtocolError::NotHex);
    }
    Ok(info.to_vec())
}

// [@ANCHOR: seplos_rs_exchange]
/// Send `request` and read one reply frame from `port`, returning its validated INFO bytes.
///
/// The reply is read as the 13-byte header, then exactly the advertised INFO length, then the
/// 4-byte checksum and the terminating CR, so a short or garbled frame ends in a timeout or an
/// error rather than a desynchronised stream.
pub fn exchange<P: Read + Write>(port: &mut P, request: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    port.write_all(request)?;
    port.flush()?;
    let mut frame = vec![0u8; 13];
    port.read_exact(&mut frame)?;
    if frame.first() != Some(&b'~') {
        return Err(ProtocolError::BadStart);
    }
    let length = hex4(frame.get(9..13).ok_or(ProtocolError::Truncated)?)?;
    let info_len = usize::from(length & 0x0fff);
    let mut rest = vec![0u8; info_len + 5];
    port.read_exact(&mut rest)?;
    frame.extend_from_slice(&rest);
    decode_reply(&frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_checksum_matches_protocol_example() {
        // INFO length 2 gives LENGTH "E002".
        assert_eq!(length_checksum(2) | 2, 0xE002);
        assert_eq!(length_checksum(0), 0);
    }

    // Tests [@ANCHOR: seplos_rs_encode_request]
    #[test]
    fn request_frame_is_well_formed() {
        let f = encode_request(1, CMD_TELEMETRY_GET, b"01");
        assert_eq!(&f[..15], b"~20014642E00201");
        assert_eq!(f.last(), Some(&b'\r'));
        // checksum: 0x10000 - sum("20014642E00201") = 0xFD35
        assert_eq!(&f[15..19], b"FD35");
    }

    // Tests [@ANCHOR: seplos_rs_decode_reply]
    #[test]
    fn reply_round_trip_and_corruption() {
        // Build a "reply" with the same framing; a reply has the response code in the CID2 slot.
        let f = encode_request(1, 0x00, b"ABCD");
        assert_eq!(decode_reply(&f).ok().as_deref(), Some(&b"ABCD"[..]));
        let mut bad = f.clone();
        bad[14] = b'0';
        assert!(matches!(
            decode_reply(&bad),
            Err(ProtocolError::BadChecksum)
        ));
        let mut bad = f.clone();
        bad[9] = b'0';
        assert!(decode_reply(&bad).is_err());
        assert!(matches!(
            decode_reply(&f[..10]),
            Err(ProtocolError::Truncated)
        ));
    }

    #[test]
    fn nonzero_response_code_is_an_error() {
        let f = encode_request(1, 0x02, b"");
        assert!(matches!(decode_reply(&f), Err(ProtocolError::Response(2))));
    }

    #[test]
    fn exchange_reads_exactly_one_frame() {
        struct Fake {
            reply: std::io::Cursor<Vec<u8>>,
        }
        impl Read for Fake {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.reply.read(b)
            }
        }
        impl Write for Fake {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut p = Fake {
            reply: std::io::Cursor::new(encode_request(1, 0, b"00FF")),
        };
        assert_eq!(exchange(&mut p, b"x").ok().as_deref(), Some(&b"00FF"[..]));
    }

    /// Regression for the seplos_c reply-read offset bug: a reply whose INFO is shorter than the
    /// 5 bytes seplos_c had already consumed (here 0 and 2 bytes) must still decode.
    // Tests [@ANCHOR: seplos_rs_exchange]
    #[test]
    fn short_info_replies_decode() {
        for info in [&b""[..], &b"0A"[..]] {
            let mut p = std::io::Cursor::new(encode_request(1, 0, info));
            let mut port = Duplex(&mut p);
            assert_eq!(exchange(&mut port, b"x").ok().as_deref(), Some(info));
        }
    }

    /// The manual's example request: INFO length 2 gives LENGTH "E002" (see `length_checksum`).
    #[test]
    fn manual_length_field_example() {
        let f = encode_request(0, CMD_TELEMETRY_GET, b"00");
        assert_eq!(&f[..13], b"~20004642E002".as_slice());
    }

    struct Duplex<'a>(&'a mut std::io::Cursor<Vec<u8>>);
    impl Read for Duplex<'_> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Duplex<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // Tests [@ANCHOR: seplos_rs_protocol_error_display]
    #[test]
    fn protocol_errors_display() {
        assert!(ProtocolError::BadChecksum.to_string().contains("checksum"));
        assert!(ProtocolError::Response(2).to_string().contains("0x02"));
        assert!(ProtocolError::Truncated.to_string().contains("short"));
    }

    // Tests [@ANCHOR: seplos_rs_hex4]
    // Tests [@ANCHOR: seplos_rs_hex_digit]
    #[test]
    fn hex_decoding() {
        assert_eq!(hex4(b"E002").ok(), Some(0xE002));
        assert!(hex4(b"fe d4").is_err());
        assert!(matches!(hex4(b"E0G2"), Err(ProtocolError::NotHex)));
        assert!(matches!(hex4(b"E0"), Err(ProtocolError::Truncated)));
    }
}
