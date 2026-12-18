// SPDX-License-Identifier: AGPL-3.0-or-later
//! The emergency controller: a pure, time-injected state machine, so a simulator can drive it.
//!
//! There are two reasons for an emergency, kept as a set; it ends only when neither holds.
//!
//! **Battery.** It begins below [`ENTER_SOC_PERCENT`] (any clock), or, with a trusted clock, when
//! the panels do not carry the load: in useful daylight (see [`crate::sun`]) the battery is not
//! full (a full battery on float charge draws about 0 A, which is not a fault) and its net
//! current is a real discharge (below `-discharge_enter_amps`) at *every* poll for
//! `daylight_confirm_secs` without a break. Any poll that is not a discharge (a cloud brightening,
//! a missed reading, dusk, an emergency) restarts the count, and the count restarts when an
//! emergency ends (the loads are only back on from then), so clouds that dip the net current
//! around zero never enter, and an emergency can re-enter at most `daylight_confirm_secs` after it
//! ended. It ends once the state of charge is at least
//! [`EXIT_SOC_PERCENT`] and, with a trusted clock, the battery is full or charging (charging itself proves the sun, at any elevation),
//! all continuously for `exit_hold`. With an untrusted clock (degraded mode) the sun is unknowable
//! and only the charge counts.
//!
//! **Starlink** (only when the network relay is configured, `starlink_enabled`: otherwise the dish
//! cannot be cut and the reason does not exist). The internet (see [`crate::link`]) was
//! unreachable for 15 minutes. Emergency mode powers the dish off, so only a *test window* can
//! clear it: in a Starlink-only emergency, every `test_interval` while the battery charges in
//! daylight (degraded mode: charge at least [`ENTER_SOC_PERCENT`]), the emergency is left for
//! `test_window`; if the internet answers the controller stays out, otherwise (after a final probe)
//! it enters the emergency again.
//!
//! If the controller cannot decide (no battery reading for `blind_secs`, or the emergency target
//! cannot be queried) it prefers normal mode, with Starlink on. A hook that reports failure is
//! retried every `hook_retry_secs`.

use crate::link::Link;

/// An emergency begins below this state of charge, in percent (any clock).
pub const ENTER_SOC_PERCENT: f32 = 30.0;
/// At or above this state of charge the battery counts as full: no charge current is expected.
pub const FULL_SOC_PERCENT: f32 = 90.0;
/// A battery emergency ends only at or above this state of charge, in percent.
pub const EXIT_SOC_PERCENT: f32 = 40.0;
/// The maximum-duration backstop ends an emergency only at or above this state of charge, in percent.
pub const BACKSTOP_SOC_PERCENT: f32 = 50.0;
/// A test window is cut short at or below this state of charge, in percent.
pub const ABORT_SOC_PERCENT: f32 = 20.0;

// [@ANCHOR: seplos_rs_type_config]
/// Timing, in seconds (and the discharge line, in amps).
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// No successful internet check for this long is a Starlink failure.
    pub starlink_down_secs: u64,
    /// Whether the Starlink reason exists (the network relay is configured, so the dish can be cut).
    pub starlink_enabled: bool,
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
    /// After a failed backstop end the still active target is not adopted for this long.
    pub charge_dwell: u64,
    /// In useful daylight the net battery current must stay below `-discharge_enter_amps` this
    /// long, continuously, before the panels count as not carrying the load.
    pub daylight_confirm_secs: u64,
    /// Net discharge (amps, positive number) that counts as the panels not carrying the load.
    pub discharge_enter_amps: f32,
    /// The exit condition must hold this long without a break before a battery emergency ends.
    pub exit_hold: u64,
    /// A freshly powered dish needs this long before it can answer; it is not counted as down.
    pub warmup_secs: u64,
    /// Seconds before a hook that reported failure is run again.
    pub hook_retry_secs: u64,
    /// An emergency older than this ends when the battery is at least [`BACKSTOP_SOC_PERCENT`]
    /// and the sun is useful (so the daylight test can confirm again the same day).
    pub max_emergency_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            starlink_down_secs: 15 * 60,
            starlink_enabled: true,
            test_interval: 3 * 3600,
            test_window: 15 * 60,
            reconcile_interval: 3600,
            net_check_interval: 60,
            blind_secs: 3600,
            charge_dwell: 3600,
            daylight_confirm_secs: 1800,
            discharge_enter_amps: 1.0,
            exit_hold: 600,
            warmup_secs: 600,
            hook_retry_secs: 60,
            max_emergency_secs: 6 * 3600,
        }
    }
}

// [@ANCHOR: seplos_rs_type_reading]
/// What the controller knows of the battery and the sky at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// State of charge, percent.
    pub soc: f32,
    /// The battery counts as charging (current above the configured threshold).
    pub charging: bool,
    /// Net battery current in amps (positive charging, negative discharging).
    pub amps: f32,
    /// The system clock can be trusted.
    pub clock_trusted: bool,
    /// The *useful* sun is up at the installation (above `sun::USEFUL_SUN_ELEVATION_DEG`, not
    /// geometric sunrise). Meaningless when the clock is untrusted.
    pub sun_up: bool,
}

// [@ANCHOR: seplos_rs_type_hook]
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
    /// Whether the emergency target is really active; `None` when that cannot be found out.
    fn system_in_emergency(&mut self) -> Option<bool>;
}

// [@ANCHOR: seplos_rs_type_mode]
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

// [@ANCHOR: seplos_rs_type_controller]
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
    /// While a failed backstop end is still being retried, the (still active) target is not adopted before this time.
    no_adopt_until: u64,
    last_reading: Option<(u64, Reading)>,
    /// Since when every poll has been a discharge in useful daylight (loads on).
    discharge_since: Option<u64>,
    clear_since: Option<u64>,
    retry: Option<(Hook, u64)>,
}

// [@ANCHOR: seplos_rs_battery_enter]
/// The battery condition that begins an emergency. `confirmed` says the panels have not carried the
/// load for `daylight_confirm_secs` (every poll a discharge in useful daylight, see
/// [`Controller`]). `sun_up` is the *useful* sun ([`crate::sun::USEFUL_SUN_ELEVATION_DEG`], not
/// geometric sunrise).
pub fn battery_enter(r: &Reading, confirmed: bool) -> bool {
    r.soc < ENTER_SOC_PERCENT
        || (r.clock_trusted && confirmed && r.sun_up && r.soc < FULL_SOC_PERCENT)
}

// [@ANCHOR: seplos_rs_battery_clear]
/// The battery condition that ends the battery reason (it must then hold for `exit_hold`).
pub fn battery_clear(r: &Reading) -> bool {
    r.soc >= EXIT_SOC_PERCENT && (!r.clock_trusted || r.soc >= FULL_SOC_PERCENT || r.charging)
}

// [@ANCHOR: seplos_rs_test_eligible]
/// Whether a Starlink test window may open: charging in daylight (degraded clock: charge of at
/// least 30 %), or no reading at all (cannot decide, so prefer Starlink on).
pub fn test_eligible(r: Option<&Reading>) -> bool {
    match r {
        None => true,
        Some(r) if r.clock_trusted => r.sun_up && (r.charging || r.soc >= FULL_SOC_PERCENT),
        Some(r) => r.soc >= ENTER_SOC_PERCENT,
    }
}

// [@ANCHOR: seplos_rs_battery_abort]
/// A window is cut short when the battery is that low again.
fn battery_abort(r: &Reading) -> bool {
    r.soc <= ABORT_SOC_PERCENT
}

impl Controller {
    /// A controller in normal mode at `now`.
    pub fn new(cfg: Config, now: u64) -> Self {
        Self {
            cfg,
            mode: Mode::Normal,
            battery: false,
            starlink: false,
            link: Link::new(now + cfg.warmup_secs, cfg.starlink_down_secs),
            last_net: None,
            last_test: now,
            last_reconcile: None,
            no_adopt_until: 0,
            last_reading: None,
            discharge_since: None,
            clear_since: None,
            retry: None,
        }
    }

    // [@ANCHOR: seplos_rs_controller_at_start]
    /// A controller for a daemon that has just (re)started at `now`: normal mode with an
    /// `emergency_end` ("startup") hook pending, so the network is restored by retrying every
    /// `hook_retry_secs` until it works, whatever the one-shot `ExecStartPre` managed (the relay
    /// board may not have been reachable yet after a Pi reset). An emergency target that is
    /// really active is adopted at the first tick, which drops the pending end.
    pub fn at_start(cfg: Config, now: u64) -> Self {
        let mut c = Self::new(cfg, now);
        c.retry = Some((Hook::End("startup".into()), now));
        c
    }

    /// Where the controller is.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    // [@ANCHOR: seplos_rs_failing_hook]
    /// The hook that last reported failure and is waiting to be run again, if any.
    pub fn failing_hook(&self) -> Option<&Hook> {
        self.retry.as_ref().map(|(h, _)| h)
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

    // [@ANCHOR: seplos_rs_hook_result]
    /// Tell the controller how a hook it returned went. A failed hook is returned again after
    /// `hook_retry_secs` if it still applies; a success cancels a pending retry.
    pub fn hook_result(&mut self, hook: &Hook, ok: bool, now: u64) {
        self.retry = if ok { None } else { Some((hook.clone(), now)) };
        if ok && matches!(hook, Hook::End(_)) && self.mode == Mode::Normal {
            // The network was just powered on: its warm-up is not Starlink being down.
            self.link.reset(now + self.cfg.warmup_secs);
            self.last_net = None;
        }
    }

    fn net_due(&self, now: u64) -> bool {
        self.last_net
            .is_none_or(|t| now.saturating_sub(t) >= self.cfg.net_check_interval.max(1))
    }

    /// The panels have not carried the load for `daylight_confirm_secs` (a continuous run).
    fn confirmed(&self, now: u64) -> bool {
        self.discharge_since
            .is_some_and(|t| now.saturating_sub(t) >= self.cfg.daylight_confirm_secs)
    }

    // [@ANCHOR: seplos_rs_left_emergency]
    fn left_emergency(&mut self, now: u64) {
        self.mode = Mode::Normal;
        self.link.reset(now + self.cfg.warmup_secs);
        self.last_net = None;
        self.discharge_since = None;
        self.clear_since = None;
    }

    // [@ANCHOR: seplos_rs_max_emergency]
    /// Whether the emergency has lasted `max_emergency_secs`, the battery is at least
    /// [`BACKSTOP_SOC_PERCENT`] and it is useful daylight on a trusted clock (so the daylight test
    /// can confirm the cause the same day; at night a restore could only drain the battery).
    fn backstop_due(&self, now: u64, have: Option<&Reading>) -> bool {
        now.saturating_sub(self.last_test) >= self.cfg.max_emergency_secs
            && have.is_some_and(|h| h.soc >= BACKSTOP_SOC_PERCENT && h.clock_trusted && h.sun_up)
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
        // The discharge run counts only polls in normal mode (loads on) in useful daylight.
        self.discharge_since = match reading {
            Some(r)
                if self.mode == Mode::Normal
                    && r.clock_trusted
                    && r.sun_up
                    && r.soc < FULL_SOC_PERCENT
                    && r.amps < -self.cfg.discharge_enter_amps =>
            {
                self.discharge_since.or(Some(now))
            }
            _ => None,
        };
        let mut out = Vec::new();
        let mut adopted = false;

        if let Some((h, t0)) = self.retry.take() {
            if now.saturating_sub(t0) < self.cfg.hook_retry_secs {
                self.retry = Some((h, t0));
            } else {
                match (&h, self.mode) {
                    (Hook::End(_), Mode::Normal) | (Hook::Start(_), Mode::Emergency) => out.push(h),
                    (Hook::End(_), Mode::Testing { .. }) => {
                        self.mode = Mode::Testing { started: now };
                        self.last_net = None;
                        out.push(h);
                    }
                    _ => {}
                }
            }
        }

        if self
            .last_reconcile
            .is_none_or(|t| now.saturating_sub(t) >= self.cfg.reconcile_interval)
        {
            self.last_reconcile = Some(now);
            match (self.mode, w.system_in_emergency()) {
                (Mode::Normal, Some(true))
                    if now >= self.no_adopt_until || (self.retry.is_none() && out.is_empty()) =>
                {
                    // The system is in an emergency the controller does not know of: adopt it, and
                    // the rules below end it at once when nothing holds.
                    self.mode = Mode::Emergency;
                    self.battery = have.is_some_and(|h| !battery_clear(&h));
                    self.starlink = false;
                    self.last_test = now;
                    adopted = true;
                }
                (Mode::Emergency, Some(false) | None) => {
                    // The start failed (or cannot be checked): prefer normal mode, and run the end
                    // hook so a half-done start cannot leave the dish off.
                    self.battery = false;
                    self.starlink = false;
                    self.left_emergency(now);
                    out.push(Hook::End("reconcile".into()));
                }
                (Mode::Testing { .. }, Some(true)) => {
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
                if matches!(self.retry, Some((Hook::End(_), _))) {
                    // The dish may not be powered yet (the end hook failed): that is not Starlink
                    // being down, so the countdown waits.
                    self.link.reset(now + self.cfg.warmup_secs);
                }
                if self.cfg.starlink_enabled {
                    if self.net_due(now) {
                        self.last_net = Some(now);
                        let ok = w.net_ok();
                        self.link.record(now, ok);
                    }
                    self.starlink = self.link.down(now);
                }
                let confirmed = self.confirmed(now);
                if have.is_some_and(|h| battery_enter(&h, confirmed)) {
                    self.battery = true;
                    self.clear_since = None;
                }
                if self.battery || self.starlink {
                    self.mode = Mode::Emergency;
                    self.last_test = now;
                    out.push(Hook::Start(self.reason_text()));
                }
            }
            Mode::Emergency => {
                let confirmed = self.confirmed(now);
                match have {
                    Some(h) if self.battery => {
                        if battery_clear(&h) {
                            let since = *self.clear_since.get_or_insert(now);
                            if now.saturating_sub(since) >= self.cfg.exit_hold {
                                self.battery = false;
                            }
                        } else {
                            self.clear_since = None;
                        }
                    }
                    Some(h) => {
                        self.battery = battery_enter(&h, confirmed);
                        self.clear_since = None;
                    }
                    None => self.battery = false,
                }
                if !self.battery && !self.starlink {
                    self.left_emergency(now);
                    out.push(Hook::End("recovered".into()));
                } else if self.backstop_due(now, have.as_ref()) {
                    // Backstop for any stuck state: with a healthy battery the network is restored
                    // after `max_emergency_secs`, in useful daylight. `left_emergency` restarts the
                    // discharge run and the Starlink countdown, so the emergency comes back only
                    // if the panels still do not carry the load after `daylight_confirm_secs`.
                    self.battery = false;
                    self.starlink = false;
                    self.left_emergency(now);
                    // If the end hook fails and leaves the target active, the hourly reconcile
                    // (while that hook is still being retried) must not adopt it and cut the network again inside the dwell.
                    self.no_adopt_until = now + self.cfg.charge_dwell;
                    out.push(Hook::End("max-duration".into()));
                } else if self.starlink
                    && !self.battery
                    && now.saturating_sub(self.last_test) >= self.cfg.test_interval
                    && test_eligible(have.as_ref())
                {
                    self.mode = Mode::Testing { started: now };
                    self.link.reset(now);
                    self.last_net = None;
                    out.push(Hook::End("test".into()));
                }
                if adopted && self.mode == Mode::Emergency {
                    // Adopted after a restart (which switched the dish on): cut it again.
                    out.push(Hook::Start(self.reason_text()));
                }
            }
            Mode::Testing { started } => {
                if have.is_some_and(|h| battery_abort(&h)) {
                    self.battery = true;
                    self.clear_since = None;
                    self.mode = Mode::Emergency;
                    self.last_test = now;
                    out.push(Hook::Start(self.reason_text()));
                } else {
                    let over = now.saturating_sub(started) >= self.cfg.test_window;
                    // The window's last tick always probes once more before giving up.
                    let ok = if over || self.net_due(now) {
                        self.last_net = Some(now);
                        let ok = w.net_ok();
                        self.link.record(now, ok);
                        ok
                    } else {
                        false
                    };
                    if ok {
                        self.starlink = false;
                        self.battery = false;
                        self.left_emergency(now);
                    } else if over {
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
        unknown: bool,
    }
    impl World for W {
        fn net_ok(&mut self) -> bool {
            self.net
        }
        fn system_in_emergency(&mut self) -> Option<bool> {
            (!self.unknown).then_some(self.sys)
        }
    }

    fn w(net: bool, sys: bool) -> W {
        W {
            net,
            sys,
            unknown: false,
        }
    }

    /// The default timing without the maximum-duration backstop, for tests of other rules.
    fn no_backstop() -> Config {
        Config {
            max_emergency_secs: u64::MAX / 2,
            ..Config::default()
        }
    }

    fn rd(soc: f32, sun_up: bool, charging: bool) -> Reading {
        Reading {
            soc,
            charging,
            amps: if charging { 5.0 } else { -2.0 },
            clock_trusted: true,
            sun_up,
        }
    }

    fn degraded(soc: f32) -> Reading {
        Reading {
            soc,
            charging: false,
            amps: -2.0,
            clock_trusted: false,
            sun_up: false,
        }
    }

    fn starts(h: &[Hook]) -> Option<String> {
        h.iter().find_map(|h| match h {
            Hook::Start(r) => Some(r.clone()),
            Hook::End(_) => None,
        })
    }

    /// Run `secs` seconds at 10 s steps, returning every hook; hooks succeed and move the system.
    fn run(c: &mut Controller, t: &mut u64, secs: u64, r: Option<Reading>, w: &mut W) -> Vec<Hook> {
        let mut v = Vec::new();
        let end = *t + secs;
        while *t < end {
            let h = c.tick(*t, r, w);
            for x in &h {
                w.sys = matches!(x, Hook::Start(_));
                c.hook_result(x, true, *t);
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
            !battery_enter(&rd(80.0, false, false), true),
            "night discharge is normal"
        );
        assert!(
            battery_enter(&rd(80.0, true, false), true),
            "daylight not charging"
        );
        assert!(
            !battery_enter(&rd(80.0, true, false), false),
            "held off after an end"
        );
        assert!(
            battery_enter(&rd(29.9, false, false), false),
            "below 30 always enters"
        );
        assert!(!battery_enter(&rd(30.0, false, false), true));
        assert!(
            !battery_enter(&rd(93.4, true, false), true),
            "full on float"
        );
        assert!(!battery_enter(&rd(90.0, true, false), true));
        assert!(battery_enter(&rd(89.9, true, false), true));
        // Degraded: only the charge counts, never the sun or the current.
        assert!(!battery_enter(&degraded(30.0), true));
        assert!(battery_enter(&degraded(29.9), true));
        let mut d = degraded(80.0);
        d.sun_up = true;
        assert!(!battery_enter(&d, true));
    }

    // Tests [@ANCHOR: seplos_rs_battery_enter]
    #[test]
    fn dawn_is_not_an_emergency_until_the_useful_sun() {
        use crate::sun::{elevation_deg, is_useful, USEFUL_SUN_ELEVATION_DEG};
        // 2026-12-19 at Macdoel, battery 69 %, not charging: sunrise (-0.8 deg) and 5 deg are fine.
        assert_eq!(USEFUL_SUN_ELEVATION_DEG, 15.0);
        let day = 1_797_638_400.0;
        let (lat, lon) = (41.83, -121.92);
        let sunrise = day + 15.5 * 3600.0;
        assert!(elevation_deg(sunrise, lat, lon) < 1.0);
        let sun = |t: f64| is_useful(t, lat, lon);
        assert!(
            !battery_enter(&rd(69.0, sun(sunrise), false), true),
            "sunrise"
        );
        assert!(!battery_enter(&rd(69.0, false, false), true), "5 deg");
        assert!(
            battery_enter(&rd(69.0, sun(day + 20.0 * 3600.0), false), true),
            "12+ deg"
        );
        assert!(!sun(sunrise + 3600.0));
    }

    // Tests [@ANCHOR: seplos_rs_battery_clear]
    #[test]
    fn battery_clear_rules() {
        assert!(
            battery_clear(&rd(45.0, false, true)),
            "charging proves the sun: leaving needs no sun elevation"
        );
        assert!(
            !battery_clear(&rd(45.0, true, false)),
            "sun without charging"
        );
        assert!(!battery_clear(&rd(39.9, true, true)));
        assert!(battery_clear(&rd(40.0, true, true)));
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
    fn low_battery_enters_once_and_exits_only_after_the_hold() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        assert_eq!(
            run(&mut c, &mut t, 100, Some(rd(80.0, false, false)), &mut w),
            vec![]
        );
        let h = run(&mut c, &mut t, 100, Some(rd(25.0, false, false)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
        assert_eq!(
            run(&mut c, &mut t, 100, Some(rd(35.0, true, true)), &mut w),
            vec![]
        );
        // Enough charge, but the condition must hold for ten minutes without a break.
        assert_eq!(
            run(&mut c, &mut t, 500, Some(rd(45.0, true, true)), &mut w),
            vec![]
        );
        assert_eq!(
            run(&mut c, &mut t, 10, Some(rd(45.0, true, false)), &mut w),
            vec![]
        );
        assert_eq!(
            run(&mut c, &mut t, 500, Some(rd(45.0, true, true)), &mut w),
            vec![]
        );
        let h = run(&mut c, &mut t, 200, Some(rd(45.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
        assert_eq!(c.mode(), Mode::Normal);
    }

    // Tests [@ANCHOR: seplos_rs_left_emergency]
    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn weak_sun_morning_cannot_flap_the_emergency() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        run(&mut c, &mut t, 100, Some(rd(25.0, false, false)), &mut w);
        // Loads off: 0.6 A of weak sun counts as charging, 60 %: the emergency ends.
        let h = run(&mut c, &mut t, 700, Some(rd(60.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
        // Loads back: net discharge in daylight. No re-entry before the confirmation time.
        assert_eq!(
            run(&mut c, &mut t, 1790, Some(rd(60.0, true, false)), &mut w),
            vec![]
        );
        // After the confirmation time the panels count as not carrying the load.
        let h = run(&mut c, &mut t, 100, Some(rd(60.0, true, false)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
        // Below 30 % no confirmation is needed.
        let mut c = Controller::new(Config::default(), 0);
        let mut w2 = w2_normal();
        let mut t = 0;
        run(&mut c, &mut t, 100, Some(rd(25.0, false, false)), &mut w2);
        run(&mut c, &mut t, 700, Some(rd(60.0, true, true)), &mut w2);
        let h = run(&mut c, &mut t, 100, Some(rd(29.0, true, false)), &mut w2);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
    }

    fn w2_normal() -> W {
        w(true, false)
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn full_battery_never_enters_in_daylight() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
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
        let mut w = w(true, false);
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
        let h = run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(starts(&h).as_deref(), Some("starlink-down"));
        assert!(c.starlink_reason() && !c.battery_reason());
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn starlink_reason_does_not_exist_without_a_configured_network_relay() {
        let cfg = Config {
            starlink_enabled: false,
            ..Config::default()
        };
        let mut c = Controller::new(cfg, 0);
        let mut w = w(false, false);
        let mut t = 0;
        assert_eq!(
            run(&mut c, &mut t, 6 * 3600, Some(rd(95.0, true, true)), &mut w),
            vec![]
        );
        assert!(!c.starlink_reason());
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn a_charging_battery_alone_cannot_end_a_starlink_emergency() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(c.mode(), Mode::Emergency);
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
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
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
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
        let h = run(
            &mut c,
            &mut t,
            3 * 3600 + 800,
            Some(rd(95.0, true, true)),
            &mut w,
        );
        assert_eq!(h[0], Hook::End("test".into()));
        assert!(matches!(c.mode(), Mode::Testing { .. }));
        let h = run(&mut c, &mut t, 200, Some(rd(95.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::Start("starlink-down".into())]);
        assert_eq!(c.mode(), Mode::Emergency);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn the_window_probes_once_more_at_its_very_end() {
        // The internet comes up between the minute checks, right at the end of the window.
        struct Late(u64);
        impl World for Late {
            fn net_ok(&mut self) -> bool {
                self.0 += 1;
                self.0 >= 14 // only the 14th probe, the extra one at the window's end, succeeds
            }
            fn system_in_emergency(&mut self) -> Option<bool> {
                Some(false)
            }
        }
        let cfg = Config {
            net_check_interval: 70,
            ..Config::default()
        };
        let mut c = Controller::new(cfg, 0);
        c.mode = Mode::Testing { started: 0 };
        c.starlink = true;
        let mut lw = Late(0);
        let mut t = 0;
        let mut hooks = vec![];
        while t <= 900 {
            hooks.extend(c.tick(t, Some(rd(95.0, true, true)), &mut lw));
            t += 10;
        }
        assert_eq!(hooks, vec![], "the final probe at 900 s saw the internet");
        assert_eq!(c.mode(), Mode::Normal);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn no_test_window_at_night_or_without_charging() {
        let mut c = Controller::new(no_backstop(), 0);
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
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
    fn no_test_window_while_the_battery_reason_holds() {
        let mut c = Controller::new(no_backstop(), 0);
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
        run(&mut c, &mut t, 100, Some(rd(15.0, false, false)), &mut w);
        assert_eq!(c.reason_text(), "battery+starlink-down");
        // Daylight, charging, but the battery is still low: no window for 6 hours.
        assert_eq!(
            run(&mut c, &mut t, 6 * 3600, Some(rd(35.0, true, true)), &mut w),
            vec![]
        );
        // Once the battery clears, the Starlink-only emergency gets its window.
        let h = run(&mut c, &mut t, 3 * 3600, Some(rd(60.0, true, true)), &mut w);
        assert!(h.contains(&Hook::End("test".into())));
    }

    // Tests [@ANCHOR: seplos_rs_battery_abort]
    // Tests [@ANCHOR: seplos_rs_reason_text]
    #[test]
    fn low_battery_aborts_a_test_window() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(rd(95.0, true, true)), &mut w);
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
        let mut w = w(true, false);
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
            run(&mut c, &mut t, 700, Some(degraded(35.0)), &mut w),
            vec![]
        );
        assert_eq!(
            run(&mut c, &mut t, 700, Some(degraded(40.0)), &mut w),
            vec![Hook::End("recovered".into())]
        );
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn degraded_clock_tests_starlink_without_the_sun() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(false, false);
        let mut t = 0;
        run(&mut c, &mut t, 1600, Some(degraded(50.0)), &mut w);
        assert_eq!(c.mode(), Mode::Emergency);
        let h = run(&mut c, &mut t, 3 * 3600, Some(degraded(50.0)), &mut w);
        assert_eq!(h, vec![Hook::End("test".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn no_battery_reading_for_an_hour_prefers_normal() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        run(&mut c, &mut t, 100, Some(rd(15.0, false, false)), &mut w);
        assert_eq!(c.mode(), Mode::Emergency);
        assert_eq!(run(&mut c, &mut t, 3000, None, &mut w), vec![]);
        let h = run(&mut c, &mut t, 1600, None, &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn reconcile_ends_an_emergency_the_controller_forgot() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, true);
        let h = c.tick(0, Some(rd(80.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
        assert_eq!(c.mode(), Mode::Normal);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn reconcile_adopts_an_emergency_that_still_holds() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, true);
        assert_eq!(
            c.tick(0, Some(rd(25.0, true, true)), &mut w),
            vec![Hook::Start("battery".into())],
            "the dish is cut again after a restart switched it on"
        );
        assert_eq!(c.mode(), Mode::Emergency);
        let h = run(&mut c, &mut 10, 800, Some(rd(45.0, true, true)), &mut w);
        assert_eq!(h, vec![Hook::End("recovered".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn a_failed_start_that_left_the_target_inactive_is_undone_with_an_end_hook() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let h = c.tick(0, Some(rd(25.0, false, false)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
        // The target never became active (the dish may be off): the next reconcile ends it.
        let mut t = 10;
        let mut got = vec![];
        while t <= 3700 {
            got.extend(c.tick(t, Some(rd(60.0, false, false)), &mut w));
            t += 10;
        }
        assert_eq!(got[0], Hook::End("reconcile".into()));
        // A systemctl that cannot be run counts the same way.
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: true,
            sys: true,
            unknown: true,
        };
        c.tick(0, Some(rd(25.0, false, false)), &mut w);
        let h = c.tick(3600, Some(rd(25.0, false, false)), &mut w);
        assert_eq!(h[0], Hook::End("reconcile".into()));
    }

    // Tests [@ANCHOR: seplos_rs_hook_result]
    #[test]
    fn a_failed_hook_is_retried_and_a_success_cancels_the_retry() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let start = c.tick(0, Some(rd(25.0, false, false)), &mut w);
        c.hook_result(&start[0], false, 0);
        w.sys = true;
        assert_eq!(c.tick(30, Some(rd(25.0, false, false)), &mut w), vec![]);
        let again = c.tick(60, Some(rd(25.0, false, false)), &mut w);
        assert_eq!(again, start);
        c.hook_result(&again[0], true, 60);
        assert_eq!(c.tick(200, Some(rd(25.0, false, false)), &mut w), vec![]);
        // A retry that no longer applies is dropped.
        let mut c = Controller::new(Config::default(), 0);
        let mut w2 = w2_normal();
        let start = c.tick(0, Some(rd(25.0, false, false)), &mut w2);
        c.hook_result(&Hook::End("recovered".into()), false, 0);
        assert_eq!(c.tick(100, Some(rd(25.0, false, false)), &mut w2), vec![]);
        let _ = start;
    }

    /// Hooks with the time each ran, over `secs` seconds at 10 s steps.
    fn timed(
        c: &mut Controller,
        t: &mut u64,
        secs: u64,
        r: Option<Reading>,
        w: &mut W,
    ) -> Vec<(u64, Hook)> {
        let mut v = Vec::new();
        let end = *t + secs;
        while *t < end {
            let h = c.tick(*t, r, w);
            for x in &h {
                w.sys = matches!(x, Hook::Start(_));
                c.hook_result(x, true, *t);
                v.push((*t, x.clone()));
            }
            *t += 10;
        }
        v
    }

    // Tests [@ANCHOR: seplos_rs_max_emergency]
    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn a_battery_emergency_that_never_clears_ends_at_the_backstop_with_soc_50() {
        // 60 % in daylight but never charging: it enters, and nothing in the exit rule can end it.
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        let v = timed(
            &mut c,
            &mut t,
            7 * 3600 + 1800,
            Some(rd(60.0, true, false)),
            &mut w,
        );
        let ends: Vec<_> = v
            .iter()
            .filter(|(_, h)| matches!(h, Hook::End(_)))
            .collect();
        assert_eq!(ends.len(), 1, "{v:?}");
        assert_eq!(ends[0].1, Hook::End("max-duration".into()));
        // It entered after the 30 minute confirmation; the backstop is 6 h after that.
        assert_eq!(ends[0].0, 1800 + 6 * 3600);
        // The panels still do not carry the load: re-entry after one more confirmation time.
        let starts: Vec<u64> = v
            .iter()
            .filter(|(_, h)| matches!(h, Hook::Start(_)))
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(starts.len(), 2, "{v:?}");
        assert_eq!(starts[0], 1800, "{v:?}");
        assert!(
            (1800 + 6 * 3600 + 1800..=1800 + 6 * 3600 + 1820).contains(&starts[1]),
            "{v:?}"
        );
    }

    // Tests [@ANCHOR: seplos_rs_max_emergency]
    #[test]
    fn the_backstop_never_ends_an_emergency_below_50_percent() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        let v = timed(
            &mut c,
            &mut t,
            12 * 3600,
            Some(rd(45.0, true, false)),
            &mut w,
        );
        assert!(v.iter().all(|(_, h)| matches!(h, Hook::Start(_))), "{v:?}");
        // Flat battery at night: a true emergency lasts as long as it lasts.
        let mut c = Controller::new(Config::default(), 0);
        let mut w = W {
            net: true,
            sys: false,
            unknown: false,
        };
        let mut t = 0;
        let v = timed(
            &mut c,
            &mut t,
            12 * 3600,
            Some(rd(20.0, false, false)),
            &mut w,
        );
        assert_eq!(v.len(), 1, "{v:?}");
    }

    // Tests [@ANCHOR: seplos_rs_max_emergency]
    #[test]
    fn a_stuck_starlink_only_emergency_ends_at_the_backstop_and_needs_the_countdown_again() {
        // Night, 60 %, no charge: no test window may open, and the backstop waits for useful
        // daylight (a restore at night could not be confirmed and would only drain the battery).
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(false, false);
        let mut t = 0;
        let mut v = timed(
            &mut c,
            &mut t,
            7 * 3600,
            Some(rd(60.0, false, false)),
            &mut w,
        );
        assert!(v.iter().all(|(_, h)| matches!(h, Hook::Start(_))), "{v:?}");
        v.extend(timed(
            &mut c,
            &mut t,
            3600,
            Some(rd(60.0, true, false)),
            &mut w,
        ));
        let end = v
            .iter()
            .find(|(_, h)| matches!(h, Hook::End(_)))
            .expect("an end");
        assert_eq!(end.1, Hook::End("max-duration".into()), "{v:?}");
        assert_eq!(end.0, 7 * 3600, "{v:?}");
        // The dish needs its warm-up and the 15-minute countdown before Starlink can cut again.
        let again = v
            .iter()
            .filter(|(_, h)| matches!(h, Hook::Start(_)))
            .nth(1)
            .expect("re-entry while the internet stays down");
        assert!(
            again.0 >= end.0 + 25 * 60,
            "re-entered {} s after the end",
            again.0 - end.0
        );
    }

    // Tests [@ANCHOR: seplos_rs_max_emergency]
    #[test]
    fn the_backstop_limit_is_configurable() {
        let cfg = Config {
            max_emergency_secs: 3600,
            ..Config::default()
        };
        let mut c = Controller::new(cfg, 0);
        let mut w = w(true, false);
        let mut t = 0;
        let v = timed(
            &mut c,
            &mut t,
            2 * 3600,
            Some(rd(60.0, true, false)),
            &mut w,
        );
        assert_eq!(
            v.iter()
                .find(|(_, h)| matches!(h, Hook::End(_)))
                .map(|(t, _)| *t),
            Some(1800 + 3600)
        );
    }

    // Tests [@ANCHOR: seplos_rs_failing_hook]
    #[test]
    fn a_failing_hook_is_reported_until_it_works() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        assert_eq!(c.failing_hook(), None);
        let start = c.tick(0, Some(rd(25.0, false, false)), &mut w);
        c.hook_result(&start[0], false, 0);
        assert_eq!(c.failing_hook(), Some(&start[0]));
        // Still failing after a retry and a second failure: reported every time.
        w.sys = true;
        let again = c.tick(60, Some(rd(25.0, false, false)), &mut w);
        assert_eq!(again, start);
        c.hook_result(&again[0], false, 60);
        assert_eq!(c.failing_hook(), Some(&start[0]));
        c.hook_result(&again[0], true, 120);
        assert_eq!(c.failing_hook(), None);
    }

    // Tests [@ANCHOR: seplos_rs_controller_at_start]
    #[test]
    fn a_started_controller_retries_the_end_until_it_works() {
        let mut c = Controller::at_start(Config::default(), 0);
        let mut w = W {
            net: true,
            sys: false,
            unknown: false,
        };
        let r = Some(rd(45.0, false, false));
        assert_eq!(c.tick(0, r, &mut w), vec![]);
        let again = c.tick(60, r, &mut w);
        assert_eq!(again, vec![Hook::End("startup".into())]);
        // The board is still unreachable: it comes again a minute later, and again.
        c.hook_result(&again[0], false, 60);
        assert_eq!(c.tick(100, r, &mut w), vec![]);
        let again = c.tick(120, r, &mut w);
        assert_eq!(again, vec![Hook::End("startup".into())]);
        c.hook_result(&again[0], true, 120);
        assert_eq!(c.tick(300, r, &mut w), vec![], "success clears it");
    }

    // Tests [@ANCHOR: seplos_rs_controller_at_start]
    #[test]
    fn a_started_controller_never_ends_an_emergency_it_adopts() {
        let mut c = Controller::at_start(Config::default(), 0);
        let mut w = W {
            net: true,
            sys: true,
            unknown: false,
        };
        // Night, 25 %: the target is active and the battery reason holds.
        let h = c.tick(0, Some(rd(25.0, false, false)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
        c.hook_result(&h[0], true, 0);
        assert_eq!(c.tick(60, Some(rd(25.0, false, false)), &mut w), vec![]);
        assert_eq!(c.mode(), Mode::Emergency);
    }

    // Tests [@ANCHOR: seplos_rs_max_emergency]
    #[test]
    fn a_backstop_end_whose_hook_failed_is_not_undone_by_the_reconcile() {
        let cfg = Config {
            max_emergency_secs: 1000,
            reconcile_interval: 1200,
            ..Config::default()
        };
        let mut c = Controller::new(cfg, 0);
        let mut w = W {
            net: true,
            sys: false,
            unknown: false,
        };
        let r = Some(rd(60.0, true, false));
        let h = c.tick(0, Some(rd(25.0, true, false)), &mut w);
        c.hook_result(&h[0], true, 0);
        w.sys = true;
        let mut t = 10;
        let mut hooks = Vec::new();
        while t < 2700 {
            for x in c.tick(t, r, &mut w) {
                // The end hook keeps failing and leaves the target active.
                c.hook_result(&x, false, t);
                hooks.push((t, x));
            }
            t += 10;
        }
        assert!(
            hooks.iter().all(|(_, h)| matches!(h, Hook::End(_))),
            "no Start before the confirmation time: {hooks:?}"
        );
        assert_eq!(c.mode(), Mode::Normal);
    }

    /// Net current per poll, for the debounce tests.
    fn amps_rd(soc: f32, amps: f32) -> Reading {
        Reading {
            amps,
            charging: amps > 0.5,
            ..rd(soc, true, false)
        }
    }

    // Tests [@ANCHOR: seplos_rs_battery_enter]
    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn one_low_poll_in_daylight_no_longer_enters_but_half_an_hour_of_discharge_does() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        assert_eq!(
            run(&mut c, &mut t, 10, Some(amps_rd(80.0, -2.0)), &mut w),
            vec![]
        );
        assert_eq!(
            run(&mut c, &mut t, 1700, Some(amps_rd(80.0, -2.0)), &mut w),
            vec![]
        );
        let h = run(&mut c, &mut t, 200, Some(amps_rd(80.0, -2.0)), &mut w);
        assert_eq!(h, vec![Hook::Start("battery".into())]);
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn any_poll_above_the_line_restarts_the_count_and_the_line_is_exclusive() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        for _ in 0..6 {
            assert_eq!(
                run(&mut c, &mut t, 1790, Some(amps_rd(80.0, -2.0)), &mut w),
                vec![]
            );
            // One poll at -1.0 A (not below the line) resets.
            assert_eq!(
                run(&mut c, &mut t, 10, Some(amps_rd(80.0, -1.0)), &mut w),
                vec![]
            );
        }
        // A missing reading resets too.
        run(&mut c, &mut t, 1790, Some(amps_rd(80.0, -2.0)), &mut w);
        assert_eq!(run(&mut c, &mut t, 10, None, &mut w), vec![]);
        assert_eq!(
            run(&mut c, &mut t, 1790, Some(amps_rd(80.0, -2.0)), &mut w),
            vec![]
        );
    }

    // Tests [@ANCHOR: seplos_rs_controller_tick]
    #[test]
    fn dusk_resets_the_count_and_night_discharge_never_counts() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        run(&mut c, &mut t, 1700, Some(amps_rd(80.0, -2.0)), &mut w);
        let night = Reading {
            sun_up: false,
            ..amps_rd(80.0, -2.0)
        };
        assert_eq!(run(&mut c, &mut t, 10, Some(night), &mut w), vec![]);
        assert_eq!(
            run(&mut c, &mut t, 1790, Some(amps_rd(80.0, -2.0)), &mut w),
            vec![]
        );
        assert_eq!(run(&mut c, &mut t, 7200, Some(night), &mut w), vec![]);
    }

    // Tests [@ANCHOR: seplos_rs_max_emergency]
    #[test]
    fn the_backstop_waits_for_useful_daylight_and_re_entry_needs_one_confirmation() {
        let mut c = Controller::new(Config::default(), 0);
        let mut w = w(true, false);
        let mut t = 0;
        let night = Reading {
            sun_up: false,
            ..amps_rd(60.0, -0.15)
        };
        // Entered at low charge, then held through a night above 50 %: no backstop at night.
        run(&mut c, &mut t, 100, Some(rd(25.0, false, false)), &mut w);
        let h = run(&mut c, &mut t, 8 * 3600, Some(night), &mut w);
        assert_eq!(h, vec![], "no restore at night");
        // First useful daylight (loads still cut, snow): the backstop fires at once ...
        let day_off = amps_rd(60.0, -0.15);
        let h = run(&mut c, &mut t, 20, Some(day_off), &mut w);
        assert_eq!(h, vec![Hook::End("max-duration".into())]);
        // ... the loads are back (net -1.7 A), and only after the confirmation time it re-enters.
        let on = amps_rd(60.0, -1.7);
        assert_eq!(run(&mut c, &mut t, 1790, Some(on), &mut w), vec![]);
        assert_eq!(
            run(&mut c, &mut t, 30, Some(on), &mut w),
            vec![Hook::Start("battery".into())]
        );
    }
}
