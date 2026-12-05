// SPDX-License-Identifier: AGPL-3.0-or-later
//! The on-air format is per session: a caller tries each configured format in turn, a listening station takes the
//! format of the call it hears, and a link ignores codes and data in the other format.
use xara_arq::fm;
use xara_arq::hf::session::{Config, CtrlIn, Output, Session, State, Tx};
use xara_arq::time::{SECOND, Time};
use xara_phy::fm::frame::Record0;
use xara_phy::fm::level::FmBandwidth;
use xara_phy::format::Format;
use xara_phy::hf::ctrl::Fmt;
use xara_phy::hf::level::Bandwidth;

const CONNECT: u32 = 26;
const CONNECT_REPLY_Q4: u32 = 18;

/// A generated named keying stands in for VARA's 2027 files (a listener only takes 2027 once its tables are loaded).
fn tables() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("xara-format-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        xara_phy::keying::write(&dir.join("hf"), "SESSION", &xara_phy::keying::hf("SESSION")).unwrap();
        xara_phy::keying::write(&dir.join("fm"), "SESSION", &xara_phy::keying::fm("SESSION")).unwrap();
        xara_phy::hf::load_2027_tables(&dir.join("hf")).unwrap();
        xara_phy::fm::code::load_2027_tables(&dir.join("fm")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    });
}

fn txs(s: &mut Session) -> Vec<Tx> {
    std::iter::from_fn(|| s.pop()).filter_map(|o| if let Output::Tx(t) = o { Some(t) } else { None }).collect()
}

fn both() -> Config {
    tables();
    let mut cfg = Config::new(Bandwidth::Hz2300, "N0CALL");
    cfg.formats = Some(vec![Format::Legacy, Format::Y2027]);
    cfg
}

#[test]
fn hf_caller_alternates_formats_per_attempt() {
    let mut s = Session::new(both());
    s.connect(0, None, "N1CALL");
    let mut now: Time = 0;
    let mut seen = Vec::new();
    for _ in 0..4 {
        let t = txs(&mut s);
        assert!(matches!(t[..], [Tx::Ctrl { code: CONNECT, .. }]), "{t:?}");
        seen.push(s.format());
        assert_eq!(s.rx_formats(), [s.format()], "a caller listens in its attempt's format only");
        now += SECOND;
        s.on_tx_done(now);
        while let Some(d) = s.next_deadline() {
            now = now.max(d);
            s.poll(now);
            if s.state() != State::Calling || s.attempts() as usize > seen.len() {
                break;
            }
        }
    }
    assert_eq!(seen, [Format::Legacy, Format::Y2027, Format::Legacy, Format::Y2027]);
    // a reply in the format of the current (fifth) attempt links; the link keeps that format
    assert!(matches!(txs(&mut s)[..], [Tx::Ctrl { code: CONNECT, .. }]));
    now += SECOND;
    s.on_tx_done(now);
    let f = s.format();
    now += SECOND / 5;
    s.on_ctrl_as(now, CtrlIn { code: CONNECT_REPLY_Q4, fmt: Fmt::F1, hits: 15, snr_norm: 20.0, t_end: now }, f);
    assert_eq!(s.state(), State::HeaderSent);
    assert_eq!(s.format(), f);
}

#[test]
fn hf_listener_answers_in_the_format_it_heard() {
    for heard in Format::ALL {
        let mut s = Session::new(both());
        txs(&mut s);
        assert_eq!(s.rx_formats(), Format::ALL, "listening in both");
        let c = CtrlIn { code: CONNECT, fmt: Fmt::F0, hits: 31, snr_norm: 20.0, t_end: SECOND };
        s.on_ctrl_as(SECOND, c, heard);
        assert_eq!(s.state(), State::Answering, "{heard:?}");
        assert_eq!(s.format(), heard);
        assert_eq!(s.rx_formats(), [heard]);
        assert!(!txs(&mut s).is_empty(), "answers");
    }
}

#[test]
fn hf_listener_on_legacy_only_ignores_a_2027_call() {
    let mut cfg = both();
    cfg.formats = Some(vec![Format::Legacy]);
    let mut s = Session::new(cfg);
    txs(&mut s);
    let c = CtrlIn { code: CONNECT, fmt: Fmt::F0, hits: 31, snr_norm: 20.0, t_end: SECOND };
    s.on_ctrl_as(SECOND, c, Format::Y2027);
    assert_eq!(s.state(), State::Listen);
    assert!(txs(&mut s).is_empty());
}

#[test]
fn fm_caller_alternates_and_listener_adopts() {
    tables();
    let mut cfg = fm::Config::new(FmBandwidth::Narrow, "N0CALL");
    cfg.formats = Some(vec![Format::Legacy, Format::Y2027]);
    let mut s = fm::Session::new(cfg.clone());
    assert!(s.connect(0, None, "N1CALL", &[]));
    assert_eq!(s.format(), Format::Legacy);

    let mut l = fm::Session::new(cfg);
    let rec = Record0::connect("N1CALL", "N0CALL", "", "", false, false).to_bytes().unwrap();
    l.on_record0_as(SECOND, &rec, 20.0, Format::Y2027);
    assert_eq!(l.format(), Format::Y2027);
    assert_eq!(l.rx_formats(), [Format::Y2027]);
}

#[test]
fn hf_stray_code_in_the_other_format_leaves_the_format_alone() {
    let mut s = Session::new(both());
    txs(&mut s);
    // not a connect request: a listener accepts nothing else
    let stray = CtrlIn { code: 5, fmt: Fmt::F0, hits: 31, snr_norm: 20.0, t_end: SECOND };
    s.on_ctrl_as(SECOND, stray, Format::Y2027);
    assert_eq!((s.state(), s.format()), (State::Listen, Format::Legacy));
    assert!(txs(&mut s).is_empty());
    // a real connect in the other format is taken
    let c = CtrlIn { code: CONNECT, fmt: Fmt::F0, hits: 31, snr_norm: 20.0, t_end: SECOND };
    s.on_ctrl_as(SECOND, c, Format::Y2027);
    assert_eq!((s.state(), s.format()), (State::Answering, Format::Y2027));
}

#[test]
fn fm_stray_record_in_the_other_format_leaves_the_format_alone() {
    tables();
    let mut cfg = fm::Config::new(FmBandwidth::Narrow, "N0CALL");
    cfg.formats = Some(vec![Format::Legacy, Format::Y2027]);
    let mut s = fm::Session::new(cfg);
    let rec = |to: &str| Record0::connect("N1CALL", to, "", "", false, false).to_bytes().unwrap();
    s.on_record0_as(SECOND, &[0xFF; 3], 20.0, Format::Y2027); // not a record
    s.on_record0_as(SECOND, &rec("N9ZZZ"), 20.0, Format::Y2027); // for someone else
    assert_eq!(s.format(), Format::Legacy);
    s.on_record0_as(SECOND, &rec("N0CALL"), 20.0, Format::Y2027);
    assert_eq!(s.format(), Format::Y2027);
}
