// SPDX-License-Identifier: AGPL-3.0-or-later
//! The emergency controller: a pure, time-injected state machine, so a simulator can drive it.
//!
//! There are two reasons for an emergency, kept as a set; it ends only when neither holds.
//!
//! **Battery.** With a trusted clock it begins at a state of charge of [`ENTER_SOC_PERCENT`] or
//! less, or in daylight when the battery is not charging and not full (a full battery on float
//! charge draws about 0 A, which is not a fault); it ends with the sun up, the battery charging or
//! full, and a state of charge of [`EXIT_SOC_PERCENT`]. With an untrusted clock (degraded mode) the
//! sun is unknowable, so only the state of charge counts: it begins below
//! [`DEGRADED_ENTER_SOC_PERCENT`] and ends at [`DEGRADED_EXIT_SOC_PERCENT`].
//!
//! **Starlink.** The internet (see [`crate::link`]) was unreachable for 15 minutes. Emergency mode
//! powers the dish off, so only a *test window* can clear it: every `test_interval` while the
//! battery charges in daylight (degraded mode: state of charge at least 30 %), the emergency is
//! left for `test_window`; if the internet answers the controller stays out, otherwise it enters the
//! emergency again at the window's end.
//!
//! If the controller cannot decide (no battery reading for `blind_secs`) it prefers normal mode,
//! with Starlink on.

use crate::link::Link;

/// A (trusted clock) emergency begins at or below this state of charge, in percent.
pub const ENTER_SOC_PERCENT: f32 = 20.0;
/// At or above this state of charge the battery counts as full: no charge current is expected.
pub const FULL_SOC_PERCENT: f32 = 90.0;
/// A (trusted clock) emergency ends only once the state of charge is at or above this, in percent.
pub const EXIT_SOC_PERCENT: f32 = 30.0;
/// With an untrusted clock an emergency begins below this state of charge, in percent.
pub const DEGRADED_ENTER_SOC_PERCENT: f32 = 30.0;
/// With an untrusted clock an emergency ends at or above this state of charge, in percent.
pub const DEGRADED_EXIT_SOC_PERCENT: f32 = 40.0;

/// Timing, in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// No successful internet check for this long is a Starlink failure.
    pub starlink_down_secs: u64,
    /// Seconds between test windows while the Starlink reason holds.
    pub test_interval: u64,
    /// Length of a test window (Starlink needs time to warm up).
    pub test_window: u64,
    /// Seconds between checks of the real system against the controller's state.
    pub reconcile_interval: u64,
    /// Seconds between internet checks while the network is up.
    pub net_check_interval: u64,
    /// With no battery reading for this long the battery reason is dropped.
    pub blind_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            starlink_down_secs: 15 * 60,
            test_interval: 3 * 3600,
            test_window: 15 * 60,
            reconcile_interval: 3600,
            net_check_interval: 60,
            blind_secs: 3600,
        }
    }
}

/// What the controller knows of the battery and the sky at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// State of charge, percent.
    pub soc: f32,
    /// The battery counts as charging (current above the configured threshold).
    pub charging: bool,
    /// The system clock can be trusted.
    pub clock_trusted: bool,
    /// The sun is up at the installation. Meaningless when the clock is untrusted.
    pub sun_up: bool,
}

/// A hook the caller must run, with the reason text for `SEPLOS_REASON`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hook {
    /// Run `emergency_start`.
    Start(String),
    /// Run `emergency_end`.
    End(String),
}

/// The outside world, injected so a simulator can stand in for it.
pub trait World {
    /// Whether the internet answers right now (any target).
    fn net_ok(&mut self) -> bool;
    /// Whether the emergency target is really active.
    fn system_in_emergency(&mut self) -> bool;
}

/// Where the controller is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Everything on.
    Normal,
    /// Loads (and the dish) off.
    Emergency,
    /// A Starlink test window: left the emergency at `started`.
    Testing {
        /// When the window opened.
        started: u64,
    },
}

/// The emergency controller.
#[derive(Debug, Clone)]
pub struct Controller {
    cfg: Config,
    mode: Mode,
    battery: bool,
    starlink: bool,
    link: Link,
    last_net: Option<u64>,
    last_test: u64,
    last_reconcile: Option<u64>,
    last_reading: Option<(u64, Reading)>,
}

// [@ANCHOR: seplos_rs_battery_enter]
/// The battery condition that begins an emergency.
pub fn battery_enter(r: &Reading) -> bool {
    if r.clock_trusted {
        r.soc <= ENTER_SOC_PERCENT || (r.sun_up && !r.charging && r.soc < FULL_SOC_PERCENT)
    } else {
        r.soc < DEGRADED_ENTER_SOC_PERCENT
    }
}

// [@ANCHOR: seplos_rs_battery_clear]
/// The battery condition that ends the battery reason.
pub fn battery_clear(r: &Reading) -> bool {
    if r.clock_trusted {
        r.sun_up && (r.charging || r.soc >= FULL_SOC_PERCENT) && r.soc >= EXIT_SOC_PERCENT
    } else {
        r.soc >= DEGRADED_EXIT_SOC_PERCENT
    }
}

// [@ANCHOR: seplos_rs_test_eligible]
/// Whether a Starlink test window may open: charging in daylight (degraded clock: charge of at
/// least 30 %), or no reading at all (cannot decide, so prefer Starlink on).
pub fn test_eligible(r: Option<&Reading>) -> bool {
    match r {
        None => true,
        Some(r) if r.clock_trusted => r.sun_up && (r.charging || r.soc >= FULL_SOC_PERCENT),
        Some(r) => r.soc >= DEGRADED_ENTER_SOC_PERCENT,
    }
}

// [@ANCHOR: seplos_rs_battery_abort]
/// A window is cut short when the battery is that low again.
fn battery_abort(r: &Reading) -> bool {
    if r.clock_trusted {
        r.soc <= ENTER_SOC_PERCENT
    } else {
        r.soc < DEGRADED_ENTER_SOC_PERCENT
    }
}

impl Controller {
    /// A controller in normal mode at `now`.
    pub fn new(cfg: Config, now: u64) -> Self {
        Self {
            cfg,
            mode: Mode::Normal,
            battery: false,
            starlink: false,
            link: Link::new(now, cfg.starlink_down_secs),
            last_net: None,
            last_test: now,
            last_reconcile: None,
            last_reading: None,
        }
    }

    /// Where the controller is.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// True in an emergency or a test window (for the history).
    pub fn in_emergency(&self) -> bool {
        self.mode != Mode::Normal
    }

    /// Whether the battery reason holds.
    pub fn battery_reason(&self) -> bool {
        self.battery
    }

    /// Whether the Starlink reason holds.
    pub fn starlink_reason(&self) -> bool {
        self.starlink
    }

    // [@ANCHOR: seplos_rs_reason_text]
    /// The reasons as text for `SEPLOS_REASON`.
    pub fn reason_text(&self) -> String {
        let mut p = Vec::new();
        if self.battery {
            p.push("battery");
        }
        if self.starlink {
            p.push("starlink-down");
        }
        p.join("+")
    }

    fn net_due(&self, now: u64) -> bool {
        self.last_net
            .is_none_or(|t| now.saturating_sub(t) >= self.cfg.net_check_interval.max(1))
    }

    // [@ANCHOR: seplos_rs_controller_tick]
    /// Advance to `now` (monotonic seconds) with the latest battery reading, if the BMS answered.
    /// Returns the hooks to run, in order.
    pub fn tick(&mut self, now: u64, reading: Option<Reading>, w: &mut dyn World) -> Vec<Hook> {
        if let Some(r) = reading {
            self.last_reading = Some((now, r));
        }
        let have = self
            .last_reading
            .filter(|(t, _)| now.saturating_sub(*t) < self.cfg.blind_secs)
            .map(|(_, r)| r);
        let mut out = Vec::new();

        if self
            .last_reconcile
            .is_none_or(|t| now.saturating_sub(t) >= self.cfg.reconcile_interval)
        {
            self.last_reconcile = Some(now);
            match (self.mode, w.system_in_emergency()) {
                (Mode::Normal, true) => {
                    // The system is in an emergency the controller does not know of: adopt it, and
                    // the rules below end it at once when nothing holds.
                    self.mode = Mode::Emergency;
                    self.battery = have.is_some_and(|h| !battery_clear(&h));
                    self.starlink = false;
                    self.last_test = now;
                }
                (Mode::Emergency, false) => {
                    self.mode = Mode::Normal;
                    self.battery = false;
                    self.starlink = false;
                    self.link.reset(now);
                }
                (Mode::Testing { .. }, true) => {
                    // The window's end hook failed, so the dish was never powered: start the
                    // window over so it still gets its full warm-up.
                    self.mode = Mode::Testing { started: now };
                    self.last_net = None;
                    out.push(Hook::End("reconcile".into()));
                }
                _ => {}
            }
        }

        match self.mode {
            Mode::Normal => {
                if self.net_due(now) {
                    self.last_net = Some(now);
                    let ok = w.net_ok();
                    self.link.record(now, ok);
                }
                self.starlink = self.link.down(now);
                if have.is_some_and(|h| battery_enter(&h)) {
                    self.battery = true;
                }
                if self.battery || self.starlink {
                    self.mode = Mode::Emergency;
                    self.last_test = now;
                    out.push(Hook::Start(self.reason_text()));
                }
            }
            Mode::Emergency => {
                match have {
                    Some(h) if self.battery => self.battery = !battery_clear(&h),
                    Some(h) => self.battery = battery_enter(&h),
                    None => self.battery = false,
                }
                if !self.battery && !self.starlink {
                    self.mode = Mode::Normal;
                    self.link.reset(now);
                    self.last_net = None;
                    out.push(Hook::End("recovered".into()));
                } else if self.starlink
                    && now.saturating_sub(self.last_test) >= self.cfg.test_interval
                    && test_eligible(have.as_ref())
                {
                    self.mode = Mode::Testing { started: now };
                    self.link.reset(now);
                    self.last_net = None;
                    out.push(Hook::End("test".into()));
                }
            }
            Mode::Testing { started } => {
                if have.is_some_and(|h| battery_abort(&h)) {
                    self.battery = true;
                    self.mode = Mode::Emergency;
                    self.last_test = now;
                    out.push(Hook::Start(self.reason_text()));
                } else {
                    let ok = if self.net_due(now) {
                        self.last_net = Some(now);
                        let ok = w.net_ok();
                        self.link.record(now, ok);
                        ok
                    } else {
                        false
                    };
                    if ok {
                        self.starlink = false;
                        if self.battery && have.is_some_and(|h| !battery_clear(&h)) {
                            self.mode = Mode::Emergency;
                            self.last_test = now;
                            out.push(Hook::Start(self.reason_text()));
                        } else {
                            self.battery = false;
                            self.mode = Mode::Normal;
                        }
                    } else if now.saturating_sub(started) >= self.cfg.test_window {
                        self.mode = Mode::Emergency;
                        self.last_test = now;
                        out.push(Hook::Start(self.reason_text()));
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct W {
        net: bool,
        sys: bool,
    }
    impl World for W {
        fn net_ok(&mut self) -> bool {
            self.net
        }
        fn system_in_emergency(&mut self) -> bool {
            self.sys
        }
    }

    fn rd(soc: f32, sun_up: bool, charging: bool) -> Reading {
        Reading {
            soc,
            charging,
            clock_trusted: true,
            sun_up,
        }
    }

    fn degraded(soc: f32) -> Reading {
        Reading {
            soc,
            charging: false,
            clock_trusted: false,
            sun_up: false,
        }
    }

    fn up() -> W {
        W {
            net: true,
            sys: false,
        }
    }

    fn starts(h: &[Hook]) -> Option<String> {
        h.iter().find_map(|h| match h {
            Hook::Start(r) => Some(r.clone()),
            Hook::End(_) => None,
        })
    }

    /// Run `secs` seconds at 10 s steps, returning every hook.
    fn run(c: &mut Controller, t: &mut u64, secs: u64, r: Option<Reading>, w: &mut W) -> Vec<Hook> {
        let mut v = Vec::new();
        let end = *t + secs;
        while *t < end {
            let h = c.tick(*t, r, w);
            for x in &h {
                w.sys = matches!(x, Hook::Start(_));
            }
            v.extend(h);
            *t += 10;
        }
        v
    }

    // Tests [@ANCHOR: seplos_rs_battery_enter]
    #[test]
    fn battery_enter_rules() {
        assert!(
            !battery_enter(&rd(80.0, false, false)),
            "night discharge is normal"
        );
        assert!(
            battery_enter(&rd(80.0, true, false)),
            "daylight not charging"
        );
        assert!(battery_enter(&rd(20.0, false, false)));
        assert!(!battery_enter(&rd(20.1, false, false)));
        assert!(!battery_enter(&rd(93.4, true, false)), "full on float");
        assert!(!battery_enter(&rd(90.0, true, false)));
        assert!(battery_enter(&rd(89.9, true, false)));
        // Degraded: only the charge counts, never the sun or the current.
        assert!(!battery_enter(&degraded(30.0)));
        assert!(battery_enter(&degraded(29.9)));
        let mut d = degraded(80.0);
        d.sun_up = true;
        assert!(!battery_enter(&d));
    }

    // Tests [@ANCHOR: seplos_rs_battery_clear]
    #[test]
    fn battery_clear_rules() {
        assert!(
            !battery_clear(&rd(35.0, false, true)),
            "charging at night is not enough"
        );
        assert!(
            !battery_clear(&rd(35.0, true, false)),
            "sun without charging"
        );
        assert!(!battery_clear(&rd(29.9, true, true)));
        assert!(battery_clear(&rd(30.0, true, true)));
        assert!(
            battery_clear(&rd(93.0, true, false)),
            "full needs no current"
        );
        assert!(!battery_clear(&degraded(39.9)));
        assert!(battery_clear(&degraded(40.0)));
    }

    // Tests [@ANCHOR: seplos_rs_test_eligible]
    #[test]
    fn test_eligibility() {
        assert!(test_eligible(None));
        assert!(test_eligible(Some(&rd(50.0, true, true))));
        assert!(test_eligible(Some(&rd(95.0, true, false))));
        assert!(!test_eligible(Some(&rd(50.0, false, true))));
        assert!(!test_eligible(Some(&rd(50.0, true, false))));
        assert!(test_eligible(Some(&degraded(30.0))));
        assert!(!test_eligible(Some(&degraded(29.0))));
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn low_battery_enters_once_and_exits_with_hysteresis() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = up();
        let mut t = 0;
        assert_eq!(
            run(&mut c, &mut t, 100, Some(rd(80.0, false, false)), &mut w),
            vec![]
        );
        let h = run(&mut c, &mut t, 100, Some(rd(15.0, false, false)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
        assert_eq!(
            run(&mut c, &mut t, 100, Some(rd(25.0, true, true)), &mut w),
            vec![]
        );
        let h = run(&mut c, &mut t, 100, Some(rd(35.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
        assert_eq!(c.mode(), Mode::Normal);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn full_battery_never_enters_in_daylight() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = up();
        let mut t = 0;
        for charging in [true, false] {
            assert_eq!(
                run(&mut c, &mut t, 7200, Some(rd(93.0, true, charging)), &mut w),
                vec![]
            );
        }
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn starlink_down_fifteen_minutes_enters_and_a_short_outage_does_not() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = up();
        let mut t = 0;
        w.net = false;
        assert_eq!(
            run(&mut c, &mut t, 800, Some(rd(95.0, true, true)), &mut w),
            vec![]
        );
        w.net = true;
        assert_eq!(
            run(&mut c, &mut t, 600, Some(rd(95.0, true, true)), &mut w),
            vec![]
        );
        w.net = false;
        let h = run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(starts(&h).as_deref(), Some("starlink-down"));
        assert!(c.starlink_reason() && !c.battery_reason());
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn a_charging_battery_alone_cannot_end_a_starlink_emergency() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(c.mode(), Mode::Emergency);
        // Two hours of charging daylight, less than the test interval: still in.
        assert_eq!(
            run(&mut c, &mut t, 7000, Some(rd(95.0, true, true)), &mut w),
            vec![]
        );
        assert_eq!(c.mode(), Mode::Emergency);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn test_window_that_works_stays_out() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        w.net = true; // the snow melted, but only a window can notice
        let h = run(&mut c, &mut t, 3 * 3600, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("test".into())]);
        assert_eq!(c.mode(), Mode::Normal);
        assert!(!c.starlink_reason());
        assert_eq!(
            run(&mut c, &mut t, 7200, Some(rd(95.0, true, true)), &mut w),
            vec![]
        );
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn test_window_that_fails_re_enters_after_fifteen_minutes() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        let h = run(
            &mut c,
            &mut t,
            3 * 3600 + 800,
            Some(rd(95.0, true, true)),
            &mut w,
        );
        assert_eq!(h[0], Hook::End("test".into()));
        assert_eq!(
            c.mode(),
            Mode::Testing {
                started: h_time(&c)
            }
        );
        let h = run(&mut c, &mut t, 200, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::Start("starlink-down".into())]);
        assert_eq!(c.mode(), Mode::Emergency);
    }

    fn h_time(c: &Controller) -> u64 {
        match c.mode() {
            Mode::Testing { started } => started,
            _ => 0,
        }
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn no_test_window_at_night_or_without_charging() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(
            run(
                &mut c,
                &mut t,
                6 * 3600,
                Some(rd(60.0, false, false)),
                &mut w
            ),
            vec![]
        );
        assert_eq!(c.mode(), Mode::Emergency);
        let h = run(&mut c, &mut t, 100, Some(rd(60.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("test".into())], "the wait is not lost");
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn starlink_recovery_cannot_end_a_battery_emergency() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        // Starlink first, then the battery runs low at night: both reasons.
        run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        run(&mut c, &mut t, 100, Some(rd(15.0, false, false)), &mut w);
        assert_eq!(c.reason_text(), "battery+starlink-down");
        assert!(c.battery_reason());
        w.net = true;
        // Charge rises to 31 in daylight: test window opens (charging daylight), net works.
        let h = run(
            &mut c,
            &mut t,
            3 * 3600 + 100,
            Some(rd(25.0, true, true)),
            &mut w,
        );
        assert!(h.contains(&Hook::End("test".into())));
        assert!(
            h.contains(&Hook::Start("battery".into())),
            "back into the battery emergency"
        );
        assert!(!c.starlink_reason() && c.battery_reason());
        let h = run(&mut c, &mut t, 100, Some(rd(35.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_battery_abort]
    // Tests [@ANCHOR: seplos_rs_reason_text]
    #[test]
    fn low_battery_aborts_a_test_window() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        run(&mut c, &mut t, 1000, Some(rd(95.0, true, true)), &mut w);
        run(
            &mut c,
            &mut t,
            3 * 3600 + 20,
            Some(rd(95.0, true, true)),
            &mut w,
        );
        assert!(matches!(c.mode(), Mode::Testing { .. }));
        let h = run(&mut c, &mut t, 20, Some(rd(19.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery+starlink-down".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn degraded_clock_uses_charge_only() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = up();
        let mut t = 0;
        assert_eq!(
            run(&mut c, &mut t, 500, Some(degraded(35.0)), &mut w),
            vec![]
        );
        assert_eq!(
            run(&mut c, &mut t, 100, Some(degraded(25.0)), &mut w),
            vec![Hook::Start("battery".into())]
        );
        assert_eq!(
            run(&mut c, &mut t, 100, Some(degraded(35.0)), &mut w),
            vec![]
        );
        assert_eq!(
            run(&mut c, &mut t, 100, Some(degraded(40.0)), &mut w),
            vec![Hook::End("recovered".into())]
        );
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn degraded_clock_tests_starlink_without_the_sun() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: false,
            sys: false,
        };
        let mut t = 0;
        run(&mut c, &mut t, 1000, Some(degraded(50.0)), &mut w);
        assert_eq!(c.mode(), Mode::Emergency);
        let h = run(&mut c, &mut t, 3 * 3600, Some(degraded(50.0)), &mut w);
        assert_eq!(h, vec![Hook::End("test".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn no_battery_reading_for_an_hour_prefers_normal() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = up();
        let mut t = 0;
        run(&mut c, &mut t, 100, Some(rd(15.0, false, false)), &mut w);
        assert_eq!(c.mode(), Mode::Emergency);
        assert_eq!(run(&mut c, &mut t, 3000, None, &mut w), vec![]);
        let h = run(&mut c, &mut t, 1000, None, &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn reconcile_ends_an_emergency_the_controller_forgot() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: true,
            sys: true,
        };
        let h = c.tick(0, Some(rd(80.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
        assert_eq!(c.mode(), Mode::Normal);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn reconcile_adopts_an_emergency_that_still_holds() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: true,
            sys: true,
        };
        assert_eq!(c.tick(0, Some(rd(25.0, true, true)), &mut w), vec![]);
        assert_eq!(c.mode(), Mode::Emergency);
        w.sys = true;
        let h = run(&mut c, &mut 10, 100, Some(rd(35.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn a_failed_end_hook_is_retried_by_the_next_reconcile() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = up();
        let mut t = 0;
        run(&mut c, &mut t, 100, Some(rd(15.0, false, false)), &mut w);
        run(&mut c, &mut t, 100, Some(rd(40.0, true, true)), &mut w);
        assert_eq!(c.mode(), Mode::Normal);
        w.sys = true; // the end hook failed: the system is still in the target
        let h = run(&mut c, &mut t, 3700, Some(rd(40.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
    }
}
