// SPDX-License-Identifier: AGPL-3.0-or-later
//! The listen set is decided when a session needs it, not once per `Config`: a session started before New Year
//! (UTC+14) listens for legacy only, one started after it also for 2027 when the tables are there, and a listener
//! that is already running notices the date and the tables changing.
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use xara_arq::fm;
use xara_arq::hf::session::{Config, Session};
use xara_phy::fm::level::FmBandwidth;
use xara_phy::format::{Format, expected_at};
use xara_phy::hf::level::Bandwidth;

// 2027-01-01 00:00:00 UTC
const NY_UTC: i64 = 1_798_761_600;

fn before_with() -> Vec<Format> {
    expected_at(NY_UTC - 2 * 86_400, true)
}
fn after_with() -> Vec<Format> {
    expected_at(NY_UTC, true)
}
fn after_without() -> Vec<Format> {
    expected_at(NY_UTC, false)
}

static CLOCK: AtomicI64 = AtomicI64::new(NY_UTC - 2 * 86_400);
static TABLES: AtomicBool = AtomicBool::new(false);
fn live() -> Vec<Format> {
    expected_at(CLOCK.load(Ordering::Relaxed), TABLES.load(Ordering::Relaxed))
}

fn hf(expected: fn() -> Vec<Format>) -> Vec<Format> {
    let mut cfg = Config::new(Bandwidth::Hz2300, "N0CALL");
    cfg.expected = expected;
    Session::new(cfg).rx_formats()
}

fn fm(expected: fn() -> Vec<Format>) -> Vec<Format> {
    let mut cfg = fm::Config::new(FmBandwidth::Narrow, "N0CALL");
    cfg.expected = expected;
    fm::Session::new(cfg).rx_formats()
}

#[test]
fn each_session_decides_at_its_own_start() {
    for listen in [hf, fm] {
        assert_eq!(listen(before_with), [Format::Legacy], "before the boundary, tables present");
        assert_eq!(listen(after_with), [Format::Legacy, Format::Y2027], "after it, tables present");
        assert_eq!(listen(after_without), [Format::Legacy], "after it, tables absent");
    }
}

#[test]
fn a_running_listener_follows_the_date_and_the_tables() {
    let mut cfg = Config::new(Bandwidth::Hz2300, "N0CALL");
    cfg.expected = live;
    let h = Session::new(cfg);
    let mut cfg = fm::Config::new(FmBandwidth::Narrow, "N0CALL");
    cfg.expected = live;
    let f = fm::Session::new(cfg);
    let both = |h: &Session, f: &fm::Session| (h.rx_formats(), f.rx_formats());
    let legacy = vec![Format::Legacy];
    assert_eq!(both(&h, &f), (legacy.clone(), legacy.clone()));
    CLOCK.store(NY_UTC, Ordering::Relaxed); // midnight passes, the tables are not loaded
    assert_eq!(both(&h, &f), (legacy.clone(), legacy));
    TABLES.store(true, Ordering::Relaxed); // the tables are loaded later
    assert_eq!(both(&h, &f), (Format::ALL.to_vec(), Format::ALL.to_vec()));
}
