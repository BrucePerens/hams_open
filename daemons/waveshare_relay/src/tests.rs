// SPDX-License-Identifier: AGPL-3.0-or-later
//! Unit tests of the pure parts: CRC, framing, addresses and settings, checked against the frames printed in
//! Waveshare's development protocol for the 30CH board.

use super::config::Settings;
use super::*;

fn hex(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

#[test]
fn crc_matches_the_vendor_examples() {
    // Tests [@ANCHOR: waveshare_crc16]
    for line in [
        "01 05 00 00 FF 00 8C 3A",
        "01 05 00 FF 00 00 FD FA",
        "01 01 00 00 00 1E BC 02",
        "01 01 04 00 00 00 00 FB D1",
        "01 05 02 00 00 07 8D B0",
        "01 05 04 01 00 06 1D 38",
        "01 03 80 00 00 01 AD CA",
        "01 03 02 00 C8 B9 D2",
        "01 0F 00 00 00 1E 04 FF FF FF 3F C1 92",
    ] {
        let bytes = hex(line);
        let (body, crc) = bytes.split_at(bytes.len() - 2);
        assert_eq!(crc16(body).to_le_bytes(), [crc[0], crc[1]], "{line}");
    }
}

#[test]
fn rtu_frames_match_the_vendor_examples() {
    // Tests [@ANCHOR: waveshare_frame]
    // Tests [@ANCHOR: waveshare_pdu]
    // Tests [@ANCHOR: waveshare_action_value]
    // Tests [@ANCHOR: waveshare_action_enum]
    // Tests [@ANCHOR: waveshare_mode_enum]
    let on = pdu(0x05, 0, Action::On.value());
    assert_eq!(frame(Mode::Rtu, 1, 0, &on), hex("01 05 00 00 FF 00 8C 3A"));
    assert_eq!(
        frame(Mode::Rtu, 1, 0, &pdu(0x05, 1, Action::Off.value())),
        hex("01 05 00 01 00 00 9C 0A")
    );
    assert_eq!(
        frame(Mode::Rtu, 1, 0, &pdu(0x05, 3, Action::Toggle.value())),
        hex("01 05 00 03 55 00 02 9A")
    );
    assert_eq!(
        frame(
            Mode::Rtu,
            1,
            0,
            &pdu(0x05, ALL_RELAYS, Action::Toggle.value())
        ),
        hex("01 05 00 FF 55 00 C2 AA")
    );
    assert_eq!(
        frame(Mode::Rtu, 1, 0, &pdu(0x01, 0, CHANNELS)),
        hex("01 01 00 00 00 1E BC 02")
    );
    assert_eq!(
        frame(Mode::Rtu, 1, 0, &pdu(0x05, 0x0201, 8)),
        hex("01 05 02 01 00 08 9C 74")
    );
    assert_eq!(
        frame(Mode::Rtu, 1, 0, &pdu(0x03, 0x8000, 1)),
        hex("01 03 80 00 00 01 AD CA")
    );
}

#[test]
fn tcp_frame_matches_the_vendor_example_and_carries_the_transaction() {
    // Tests [@ANCHOR: waveshare_frame]
    let on = pdu(0x05, 0, 0xFF00);
    assert_eq!(
        frame(Mode::Tcp, 1, 0, &on),
        hex("00 00 00 00 00 06 01 05 00 00 FF 00")
    );
    assert_eq!(frame(Mode::Tcp, 1, 0x1234, &on)[..2], [0x12, 0x34]);
}

#[test]
fn channels_are_one_based_and_limited_to_thirty() {
    // Tests [@ANCHOR: waveshare_channel_address]
    assert_eq!(channel_address(1).unwrap(), 0);
    assert_eq!(channel_address(30).unwrap(), 0x1D);
    assert!(matches!(channel_address(0), Err(Error::BadChannel(0))));
    assert!(matches!(channel_address(31), Err(Error::BadChannel(31))));
}

#[test]
fn flash_intervals_are_whole_tenths_of_a_second() {
    // Tests [@ANCHOR: waveshare_flash_units]
    assert_eq!(flash_units(700).unwrap(), 7);
    assert_eq!(flash_units(3_276_700).unwrap(), 0x7FFF);
    for bad in [0, 50, 750, 3_276_800] {
        assert!(
            matches!(flash_units(bad), Err(Error::BadInterval(_))),
            "{bad}"
        );
    }
}

#[test]
fn modes_parse_and_have_the_board_default_ports() {
    // Tests [@ANCHOR: waveshare_mode_parse]
    // Tests [@ANCHOR: waveshare_mode_default_port]
    assert_eq!(Mode::parse("RTU"), Some(Mode::Rtu));
    assert_eq!(Mode::parse("tcp"), Some(Mode::Tcp));
    assert_eq!(Mode::parse("udp"), None);
    assert_eq!(Mode::Rtu.default_port(), 4196);
    assert_eq!(Mode::Tcp.default_port(), 502);
}

#[test]
fn errors_read_as_plain_sentences() {
    // Tests [@ANCHOR: waveshare_error_enum]
    // Tests [@ANCHOR: waveshare_exception_name]
    // Tests [@ANCHOR: waveshare_error_display]
    // Tests [@ANCHOR: waveshare_error_from_io]
    assert_eq!(exception_name(2), "illegal data address");
    assert_eq!(exception_name(9), "unknown");
    assert_eq!(
        Error::Exception(5, 3).to_string(),
        "board refused function 0x05: Modbus exception 3 (illegal data value)"
    );
    assert_eq!(
        Error::BadChannel(31).to_string(),
        "channel 31 is outside 1..=30"
    );
    let io: Error = std::io::Error::new(std::io::ErrorKind::TimedOut, "slow").into();
    assert!(matches!(io, Error::Io(_)));
}

#[test]
fn settings_default_to_rtu_on_4196_and_take_file_then_flag_values() {
    // Tests [@ANCHOR: waveshare_settings_struct]
    // Tests [@ANCHOR: waveshare_settings_default]
    // Tests [@ANCHOR: waveshare_settings_port]
    // Tests [@ANCHOR: waveshare_settings_apply]
    // Tests [@ANCHOR: waveshare_settings_apply_file]
    let mut s = Settings::default();
    assert_eq!(
        (s.host.clone(), s.port(), s.mode, s.unit, s.timeout_ms),
        (None, 4196, Mode::Rtu, 1, 2000)
    );
    s.apply_file("# board in the shack\nhost = 192.168.1.200  # factory address\n\nmode = tcp\n")
        .unwrap();
    assert_eq!((s.host.as_deref(), s.port()), (Some("192.168.1.200"), 502));
    s.apply("port", "1502").unwrap();
    assert_eq!(s.port(), 1502);
    assert!(s.apply_file("host 1.2.3.4").unwrap_err().contains("line 1"));
    assert!(s.apply("colour", "red").is_err());
    assert!(s.apply("mode", "udp").is_err());
    assert!(s.apply("timeout_ms", "0").is_err());
    assert!(s.apply("unit", "256").is_err());
}
