// SPDX-License-Identifier: AGPL-3.0-or-later
//! Decoding of the SEPLOS telemetry (`TELEMETRY_GET`) INFO field.

use crate::protocol::{self, ProtocolError};
use std::io::{Read, Write};

// [@ANCHOR: seplos_rs_type_telemetry]
/// The battery values the emergency logic needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Telemetry {
    /// Pack current in amps; positive while charging, negative while discharging.
    pub current_amps: f32,
    /// Total pack voltage in volts.
    pub voltage: f32,
    /// State of charge, 0.0 to 100.0 percent.
    pub state_of_charge: f32,
    /// Lowest of the cell and BMS temperature readings, degrees C; `None` when the BMS sent none.
    pub temp_min: Option<f32>,
    /// Highest of the same readings, degrees C.
    pub temp_max: Option<f32>,
}

// [@ANCHOR: seplos_rs_type_reader]
/// Cursor over the ASCII-hex INFO field.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    // [@ANCHOR: seplos_rs_telemetry_reader_take]
    fn take(&mut self, n: usize) -> Result<&[u8], ProtocolError> {
        let s = self
            .data
            .get(self.pos..self.pos + n)
            .ok_or(ProtocolError::Truncated)?;
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ProtocolError> {
        protocol::hex2(self.take(2)?)
    }
    fn u16(&mut self) -> Result<u16, ProtocolError> {
        protocol::hex4(self.take(4)?)
    }
}

// [@ANCHOR: seplos_rs_telemetry_parse]
/// Parse the INFO field of a telemetry reply.
///
/// Layout (ASCII hex): data flag(2) command group(2) cell count(2) cells(4 each) temperature count(2)
/// temperatures(4 each) current(4, signed, 10 mA) voltage(4, 10 mV) residual capacity(4) custom
/// field count(2) battery capacity(4) state of charge(4, 0.1 %) ...
pub fn parse(info: &[u8]) -> Result<Telemetry, ProtocolError> {
    let mut r = Reader { data: info, pos: 0 };
    r.take(4)?; // data flag, command group
    let cells = usize::from(r.u8()?);
    r.take(cells * 4)?;
    let temps = usize::from(r.u8()?);
    // Each reading is in tenths of a kelvin: 2981 is 25.0 C.
    let mut temp_min: Option<f32> = None;
    let mut temp_max: Option<f32> = None;
    for _ in 0..temps {
        let c = (f32::from(r.u16()?) - 2731.0) / 10.0;
        temp_min = Some(temp_min.map_or(c, |m| m.min(c)));
        temp_max = Some(temp_max.map_or(c, |m| m.max(c)));
    }
    // Two's-complement 16-bit, in units of 10 mA.
    let current = f32::from(r.u16()? as i16) / 100.0;
    let voltage = f32::from(r.u16()?) / 100.0;
    r.u16()?; // residual capacity
    r.u8()?; // number of custom fields
    r.u16()?; // battery capacity
    let soc = f32::from(r.u16()?) / 10.0;
    Ok(Telemetry {
        current_amps: current,
        voltage,
        state_of_charge: soc,
        temp_min,
        temp_max,
    })
}

// [@ANCHOR: seplos_rs_telemetry_read]
/// Ask the BMS at `address` for pack `pack` and decode the answer.
pub fn read<P: Read + Write>(
    port: &mut P,
    address: u8,
    pack: u8,
) -> Result<Telemetry, ProtocolError> {
    let mut pack_info = Vec::with_capacity(2);
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    pack_info.push(HEX[usize::from(pack >> 4)]);
    pack_info.push(HEX[usize::from(pack & 0xf)]);
    let request = protocol::encode_request(address, protocol::CMD_TELEMETRY_GET, &pack_info);
    parse(&protocol::exchange(port, &request)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h4(v: u16) -> String {
        format!("{v:04X}")
    }

    fn sample(current: u16, soc_tenths: u16) -> Vec<u8> {
        let mut s = String::from("0001"); // data flag + command group
        s.push_str("10"); // 16 cells
        for _ in 0..16 {
            s.push_str(&h4(3300));
        }
        s.push_str("06");
        for _ in 0..6 {
            s.push_str(&h4(2981));
        }
        s.push_str(&h4(current));
        s.push_str(&h4(5280)); // 52.80 V
        s.push_str(&h4(10000)); // residual 100.00 Ah
        s.push_str("04");
        s.push_str(&h4(10000));
        s.push_str(&h4(soc_tenths));
        s.push_str(&h4(10000));
        s.into_bytes()
    }

    #[test]
    fn charging_current_is_positive() {
        let t = parse(&sample(1250, 655)).ok();
        let t = t.map(|t| (t.current_amps, t.voltage, t.state_of_charge));
        assert_eq!(t, Some((12.5, 52.8, 65.5)));
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_parse]
    #[test]
    fn discharging_current_is_negative_twos_complement() {
        // -3.00 A is 0xFED4 as a 16-bit two's-complement count of 10 mA.
        let t = parse(&sample(0xFED4, 200)).ok();
        assert_eq!(t.map(|t| t.current_amps), Some(-3.0));
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_parse]
    #[test]
    fn temperatures_are_decoded_to_the_lowest_and_highest_degrees_c() {
        // 25.0 C is 2981; the sample has six of them. Replace the first with -5.0 C (2681) and the last with 31.5 C (3046).
        let mut s = String::from_utf8(sample(0, 500)).expect("ascii");
        let first = 4 + 2 + 16 * 4 + 2;
        s.replace_range(first..first + 4, "0A79");
        let last = first + 5 * 4;
        s.replace_range(last..last + 4, "0BE6");
        let t = parse(s.as_bytes()).ok();
        assert_eq!(
            t.map(|t| (t.temp_min, t.temp_max)),
            Some((Some(-5.0), Some(31.5)))
        );
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_parse]
    #[test]
    fn no_temperature_readings_give_none() {
        let t = parse(b"00010000000000000000000000000000").ok();
        assert_eq!(t.map(|t| (t.temp_min, t.temp_max)), Some((None, None)));
    }

    /// A reply with the given temperature counts (raw tenths-kelvin) and nothing else of interest.
    fn with_temps(raw: &[u16]) -> Vec<u8> {
        let mut s = String::from("0001");
        s.push_str("01");
        s.push_str(&h4(3300));
        s.push_str(&format!("{:02X}", raw.len()));
        for v in raw {
            s.push_str(&h4(*v));
        }
        s.push_str(&h4(0));
        s.push_str(&h4(5280));
        s.push_str(&h4(10000));
        s.push_str("04");
        s.push_str(&h4(10000));
        s.push_str(&h4(500));
        s.push_str(&h4(10000));
        s.into_bytes()
    }

    fn range(raw: &[u16]) -> Option<(Option<f32>, Option<f32>)> {
        parse(&with_temps(raw))
            .ok()
            .map(|t| (t.temp_min, t.temp_max))
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_parse]
    #[test]
    fn zero_one_or_several_temperature_fields_decode() {
        assert_eq!(range(&[]), Some((None, None)));
        assert_eq!(range(&[2981]), Some((Some(25.0), Some(25.0))));
        assert_eq!(
            range(&[2981, 2831, 3046, 2981]),
            Some((Some(10.0), Some(31.5)))
        );
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_parse]
    #[test]
    fn temperatures_below_freezing_and_at_the_zero_c_boundary() {
        // 2731 tenths kelvin is exactly 0.0 C; one tenth less is -0.1 C.
        assert_eq!(range(&[2731]), Some((Some(0.0), Some(0.0))));
        assert_eq!(range(&[2730]), Some((Some(-0.1), Some(-0.1))));
        assert_eq!(range(&[2731, 2730]), Some((Some(-0.1), Some(0.0))));
        // All below zero: min and max are both negative, and ordered by value, not magnitude.
        assert_eq!(range(&[2431, 2631, 2531]), Some((Some(-30.0), Some(-10.0))));
        // The lowest the 16-bit field can say.
        assert_eq!(range(&[0]), Some((Some(-273.1), Some(-273.1))));
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_reader_take]
    #[test]
    fn short_info_is_rejected() {
        assert!(matches!(parse(b"0001"), Err(ProtocolError::Truncated)));
    }

    // Tests [@ANCHOR: seplos_rs_telemetry_read]
    #[test]
    fn read_asks_for_the_pack_and_decodes() {
        struct Port {
            reply: std::io::Cursor<Vec<u8>>,
            sent: Vec<u8>,
        }
        impl Read for Port {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.reply.read(b)
            }
        }
        impl Write for Port {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.sent.extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let reply = protocol::encode_request(0, 0, &sample(1250, 655));
        let mut port = Port {
            reply: std::io::Cursor::new(reply),
            sent: Vec::new(),
        };
        let t = read(&mut port, 0, 1).ok();
        assert_eq!(t.map(|t| t.state_of_charge), Some(65.5));
        assert_eq!(
            port.sent,
            protocol::encode_request(0, protocol::CMD_TELEMETRY_GET, b"01")
        );
    }
}
