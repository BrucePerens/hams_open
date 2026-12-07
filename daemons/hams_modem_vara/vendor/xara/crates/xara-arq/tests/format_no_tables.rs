// SPDX-License-Identifier: AGPL-3.0-or-later
//! Without the 2027 tables loaded (this binary never loads them) a detected 2027 frame cannot switch a session to
//! 2027: building a 2027 object would panic.
use xara_arq::fm;
use xara_arq::hf::session::{Config, CtrlIn, Session, State};
use xara_arq::time::SECOND;
use xara_phy::fm::frame::Record0;
use xara_phy::fm::level::FmBandwidth;
use xara_phy::format::Format;
use xara_phy::hf::ctrl::Fmt;
use xara_phy::hf::level::Bandwidth;

#[test]
fn hf_2027_connect_is_ignored_without_tables() {
    let mut cfg = Config::new(Bandwidth::Hz2300, "N0CALL");
    cfg.formats = Some(vec![Format::Legacy, Format::Y2027]);
    let mut s = Session::new(cfg);
    let c = CtrlIn { code: 26, fmt: Fmt::F0, hits: 31, snr_norm: 20.0, t_end: SECOND };
    s.on_ctrl_as(SECOND, c, Format::Y2027);
    assert_eq!((s.state(), s.format()), (State::Listen, Format::Legacy));
}

#[test]
fn fm_2027_connect_is_ignored_without_tables() {
    let mut cfg = fm::Config::new(FmBandwidth::Narrow, "N0CALL");
    cfg.formats = Some(vec![Format::Legacy, Format::Y2027]);
    let mut s = fm::Session::new(cfg);
    let rec = Record0::connect("N1CALL", "N0CALL", "", "", false, false).to_bytes().unwrap();
    s.on_record0_as(SECOND, &rec, 20.0, Format::Y2027);
    assert_eq!(s.format(), Format::Legacy);
}

/// Here, not in `format_session.rs`: that binary loads the 2027 tables in the same process, and after New Year a default
/// `Config` listens for 2027 as soon as they are loaded.
#[test]
fn default_is_legacy_without_2027_tables() {
    assert_eq!(Session::new(Config::new(Bandwidth::Hz2300, "N0CALL")).rx_formats(), [Format::Legacy]);
    assert_eq!(fm::Session::new(fm::Config::new(FmBandwidth::Narrow, "N0CALL")).rx_formats(), [Format::Legacy]);
}
