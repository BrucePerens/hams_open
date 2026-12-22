// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The library's network path against the fake board, in both framings.

mod common;

use std::time::Duration;

use common::{FakeBoard, Fault, Tamper};
use waveshare_relay::{Action, Error, Flash, Mode, RelayBoard};

fn connect(fake: &FakeBoard, mode: Mode) -> RelayBoard {
    RelayBoard::connect("127.0.0.1", fake.port, mode, 1, Duration::from_millis(500)).unwrap()
}

#[test]
fn status_reads_all_thirty_relays_in_both_modes() {
    // Tests [@ANCHOR: waveshare_connect]
    // Tests [@ANCHOR: waveshare_relay_board_struct]
    // Tests [@ANCHOR: waveshare_status]
    // Tests [@ANCHOR: waveshare_transact]
    // Tests [@ANCHOR: waveshare_read_exact]
    // Tests [@ANCHOR: waveshare_read_rtu]
    // Tests [@ANCHOR: waveshare_read_tcp]
    for mode in [Mode::Rtu, Mode::Tcp] {
        let fake = FakeBoard::start(mode, Fault::None);
        fake.set_relays(&[1, 9, 30]);
        let mut board = connect(&fake, mode);
        let states = board.status().unwrap();
        let on: Vec<usize> = states
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .map(|(i, _)| i + 1)
            .collect();
        assert_eq!(on, vec![1, 9, 30], "{mode:?}");
        // A second request on the same connection uses the next transaction id and still matches.
        assert_eq!(board.status().unwrap(), states);
        assert_eq!(fake.requests()[0], vec![0x01, 0x00, 0x00, 0x00, 0x1E]);
    }
}

#[test]
fn on_off_toggle_and_all_switch_the_right_relays() {
    // Tests [@ANCHOR: waveshare_set]
    // Tests [@ANCHOR: waveshare_set_all]
    // Tests [@ANCHOR: waveshare_write_single]
    for mode in [Mode::Rtu, Mode::Tcp] {
        let fake = FakeBoard::start(mode, Fault::None);
        let mut board = connect(&fake, mode);
        board.set(5, Action::On).unwrap();
        board.set(6, Action::Toggle).unwrap();
        board.set(6, Action::Toggle).unwrap();
        board.set(30, Action::On).unwrap();
        let r = fake.relays();
        assert!(r[4] && !r[5] && r[29], "{mode:?}");
        board.set(5, Action::Off).unwrap();
        assert!(!fake.relays()[4]);
        board.set_all(Action::On).unwrap();
        assert!(fake.relays().iter().all(|on| *on));
        board.set_all(Action::Off).unwrap();
        assert!(fake.relays().iter().all(|on| !*on));
        assert_eq!(
            fake.requests().last().unwrap(),
            &vec![0x05, 0x00, 0xFF, 0x00, 0x00]
        );
    }
}

#[test]
fn bad_channels_never_reach_the_board() {
    // Tests [@ANCHOR: waveshare_set]
    let fake = FakeBoard::start(Mode::Rtu, Fault::None);
    let mut board = connect(&fake, Mode::Rtu);
    assert!(matches!(
        board.set(0, Action::On),
        Err(Error::BadChannel(0))
    ));
    assert!(matches!(
        board.flash(31, Flash::On, 500),
        Err(Error::BadChannel(31))
    ));
    assert!(matches!(
        board.flash(1, Flash::On, 150),
        Err(Error::BadInterval(150))
    ));
    assert!(fake.requests().is_empty());
}

#[test]
fn flash_sends_the_vendor_frames() {
    // Tests [@ANCHOR: waveshare_flash]
    // Tests [@ANCHOR: waveshare_flash_enum]
    let fake = FakeBoard::start(Mode::Rtu, Fault::None);
    let mut board = connect(&fake, Mode::Rtu);
    board.flash(1, Flash::On, 700).unwrap();
    board.flash(2, Flash::Off, 600).unwrap();
    assert_eq!(
        fake.requests(),
        vec![
            vec![0x05, 0x02, 0x00, 0x00, 0x07],
            vec![0x05, 0x04, 0x01, 0x00, 0x06]
        ]
    );
}

#[test]
fn version_reads_register_0x8000() {
    // Tests [@ANCHOR: waveshare_version]
    let fake = FakeBoard::start(Mode::Tcp, Fault::None);
    assert_eq!(connect(&fake, Mode::Tcp).version().unwrap(), 200);
}

#[test]
fn exceptions_bad_crc_and_silence_are_errors() {
    // Tests [@ANCHOR: waveshare_transact]
    // Tests [@ANCHOR: waveshare_read_rtu]
    let fake = FakeBoard::start(Mode::Rtu, Fault::Exception(2));
    assert!(matches!(
        connect(&fake, Mode::Rtu).set(1, Action::On),
        Err(Error::Exception(5, 2))
    ));
    let fake = FakeBoard::start(Mode::Tcp, Fault::Exception(4));
    assert!(matches!(
        connect(&fake, Mode::Tcp).status(),
        Err(Error::Exception(1, 4))
    ));
    let fake = FakeBoard::start(Mode::Rtu, Fault::BadCrc);
    assert!(matches!(
        connect(&fake, Mode::Rtu).status(),
        Err(Error::BadReply(_))
    ));
    let fake = FakeBoard::start(Mode::Rtu, Fault::Silent);
    assert!(matches!(
        connect(&fake, Mode::Rtu).status(),
        Err(Error::Io(_))
    ));
}

#[test]
fn a_refused_connection_is_an_io_error() {
    // Tests [@ANCHOR: waveshare_connect]
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let result = RelayBoard::connect("127.0.0.1", port, Mode::Rtu, 1, Duration::from_millis(500));
    assert!(matches!(result, Err(Error::Io(_))));
}

#[test]
fn a_reply_that_does_not_match_its_request_is_refused() {
    // Tests [@ANCHOR: waveshare_transact]
    // Tests [@ANCHOR: waveshare_read_rtu]
    // Tests [@ANCHOR: waveshare_read_tcp]
    // Tests [@ANCHOR: waveshare_write_single]
    // Tests [@ANCHOR: waveshare_status]
    // Tests [@ANCHOR: waveshare_version]
    fn refused<T>(r: Result<T, Error>) -> bool {
        matches!(r, Err(Error::BadReply(_)))
    }
    for (mode, tamper) in [
        (Mode::Rtu, Tamper::WrongUnit),
        (Mode::Tcp, Tamper::WrongUnit),
        (Mode::Tcp, Tamper::WrongTransaction),
        (Mode::Tcp, Tamper::ProtocolId),
        (Mode::Rtu, Tamper::NextFunction),
        (Mode::Tcp, Tamper::NextFunction),
    ] {
        let fake = FakeBoard::start(mode, Fault::Tamper(tamper));
        assert!(
            refused(connect(&fake, mode).status()),
            "{mode:?} {tamper:?}"
        );
    }
    // A write whose echo differs from the request did not do what was asked.
    for mode in [Mode::Rtu, Mode::Tcp] {
        let fake = FakeBoard::start(mode, Fault::Tamper(Tamper::EchoDiffers));
        assert!(refused(connect(&fake, mode).set(1, Action::On)), "{mode:?}");
    }
    // A read whose byte-count byte disagrees with the frame is refused.
    let fake = FakeBoard::start(Mode::Tcp, Fault::Tamper(Tamper::CountByte));
    assert!(refused(connect(&fake, Mode::Tcp).status()));
    assert!(refused(connect(&fake, Mode::Tcp).version()));
    // So is a read reply with fewer data bytes than its byte-count byte says.
    let fake = FakeBoard::start(Mode::Tcp, Fault::Tamper(Tamper::ShortData));
    assert!(refused(connect(&fake, Mode::Tcp).status()));
}
