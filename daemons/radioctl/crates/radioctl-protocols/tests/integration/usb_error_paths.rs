// SPDX-License-Identifier: AGPL-3.0-or-later
//! Refusals and bad replies of the USB engines, with exact error kinds. Fake USB only; no device.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::time::Duration;

use radioctl_core::description::RigDescription;
use radioctl_core::engine::{Inbound, ProtocolEngine};
use radioctl_core::error::ErrorKind;
use radioctl_core::op::Op;
use radioctl_core::rigfile;
use radioctl_core::units::{Hz, Level, Vfo};
use radioctl_core::usb_wire::{UsbReply, UsbStatus};
use radioctl_protocols::dwt::DwtEngine;
use radioctl_protocols::funcube::FuncubeEngine;
use radioctl_protocols::si570_usb::Si570UsbEngine;

fn load(file: &str) -> RigDescription {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../rigs")
        .join(file);
    let text = std::fs::read_to_string(path).expect("rig file");
    rigfile::parse(&text).expect("parses").description
}

fn kind<T>(r: Result<T, radioctl_core::error::RigError>) -> ErrorKind {
    r.err().expect("an error").kind
}

// Tests [@ANCHOR: radioctl_dwt_engine_encode]
#[test]
fn the_traveller_refuses_every_op_but_tuning_vfo_a_and_a_khz_beyond_sixteen_bits() {
    let mut engine = DwtEngine::new(load("digital-world-traveller.toml")).expect("engine");
    // Only the second VFO is wrong here: the capability is in the description.
    assert_eq!(
        kind(engine.encode(&Op::SetFrequency(Vfo::B, Hz(9_620_000)))),
        ErrorKind::Unsupported
    );
    assert_eq!(
        kind(engine.encode(&Op::SetFrequency(Vfo::A, Hz(65_536_000)))),
        ErrorKind::Unsupported
    );
    assert!(engine
        .encode(&Op::SetFrequency(Vfo::A, Hz(65_535_999)))
        .is_ok());
    assert_eq!(kind(engine.encode(&Op::GetMode)), ErrorKind::Unsupported);
}

// Tests [@ANCHOR: radioctl_dwt_engine_feed]
#[test]
fn a_stalled_traveller_request_is_a_nak_and_an_unasked_reply_is_unrecognised() {
    let mut engine = DwtEngine::new(load("digital-world-traveller.toml")).expect("engine");
    let t = Duration::ZERO;
    let reply = |status| {
        UsbReply {
            op: 2,
            status,
            data: Vec::new(),
        }
        .encode()
    };
    engine
        .encode(&Op::SetFrequency(Vfo::A, Hz(9_620_000)))
        .expect("set");
    assert_eq!(engine.feed(&reply(UsbStatus::Stall), t), vec![Inbound::Nak]);
    // Nothing is waiting any more, so another reply was never asked for.
    let got = engine.feed(&reply(UsbStatus::Ok), t);
    assert!(
        matches!(got.as_slice(), [Inbound::Unrecognised(_)]),
        "{got:?}"
    );
    // A timeout produces nothing: the actor's own deadline reports it.
    engine
        .encode(&Op::SetFrequency(Vfo::A, Hz(9_620_000)))
        .expect("set");
    assert!(engine.feed(&reply(UsbStatus::Timeout), t).is_empty());
}

// Tests [@ANCHOR: radioctl_funcube_gain_read]
// Tests [@ANCHOR: radioctl_funcube_engine_encode]
#[test]
fn a_funcube_refuses_levels_and_ops_its_dongle_does_not_have() {
    for file in [
        "amsat-uk-funcube-dongle.toml",
        "amsat-uk-funcube-dongle-pro-plus.toml",
    ] {
        let mut engine = FuncubeEngine::new(load(file)).expect("engine");
        assert_eq!(
            kind(engine.encode(&Op::GetLevel(Level::AfGain))),
            ErrorKind::Unsupported,
            "{file}"
        );
    }
    // The original dongle has no separate IF gain; the Pro+ has.
    let mut plain = FuncubeEngine::new(load("amsat-uk-funcube-dongle.toml")).expect("engine");
    assert_eq!(
        kind(plain.encode(&Op::GetLevel(Level::RfGain))),
        ErrorKind::Unsupported
    );
    let mut pro =
        FuncubeEngine::new(load("amsat-uk-funcube-dongle-pro-plus.toml")).expect("engine");
    assert!(pro.encode(&Op::GetLevel(Level::RfGain)).is_ok());
}

// Tests [@ANCHOR: radioctl_si570_usb_engine_new]
#[test]
fn an_si570_engine_needs_a_multiplier_and_an_si570_protocol() {
    let mut desc = load("ae9rb-peaberry-v1.toml");
    desc.usb.as_mut().expect("usb").multiplier = 0;
    assert_eq!(kind(Si570UsbEngine::new(desc)), ErrorKind::Unsupported);
    assert_eq!(
        kind(Si570UsbEngine::new(load("amsat-uk-funcube-dongle.toml"))),
        ErrorKind::Unsupported
    );
    assert_eq!(
        kind(Si570UsbEngine::new(load("elecraft-kx3.toml"))),
        ErrorKind::Unsupported
    );
}
