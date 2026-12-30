// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Starlink dish snow-melt heater policy: a pure, time-injected state machine like
//! [`crate::emergency`], so the simulator can drive both together.
//!
//! The dish normally stays `ALWAYS_OFF` (heater disabled). With the policy on, the heater is
//! allowed (`AUTO`: the dish heats only when it itself senses snow or ice) while the battery
//! can pay for it, and disabled again when it cannot. There is no weather source and the dish
//! reports no usable "snow possible" signal, so the rule is the battery alone:
//!
//! * `AUTO` when the state of charge is at least `on_soc` (60%), or at least `on_charging_soc`
//!   (50%) while charging with the useful sun up on a trusted clock;
//! * back to `OFF` below `off_soc` (45%);
//! * in between nothing changes (the hysteresis band), so a battery hovering at a threshold
//!   cannot make the mode flap;
//! * during an emergency (the dish is power-cut) or a test window nothing is called, and the
//!   wish drops to `OFF`; the dish gets `dish_boot_secs` after the emergency ends before it is called;
//! * after more than [`STALE_SOC_SECS`] of emergency the state of charge reads high (the BMS
//!   does not count a draw below about 0.48 A, so most of the emergency draw), and the heater stays
//!   `OFF` until the battery reads full while charging. A daemon restart forgets this.
//!
//! Dish calls are made only when the wish differs from the mode last applied, at most one
//! change per `min_change_secs` (10 min). A failed call is retried with a doubling backoff (1, 2,
//! 4, 8 min, then every 10 min). The caller runs each action off the poll loop and reports back.

use crate::emergency::{Reading, FULL_SOC_PERCENT};

/// Emergency seconds since the battery was last full beyond which its charge reading is not
/// believed by the heater: at 25 W at most on about 5 kWh that is up to 12 points too high, and
/// the margin from [`HeaterConfig::off_soc`] to the 40 % emergency line is only 5 since 2026-12-23,
/// which is why a reading older than this is not believed (the heater goes off).
pub const STALE_SOC_SECS: u64 = 24 * 3600;

// [@ANCHOR: seplos_rs_struct_dish_mode]
/// The two modes this policy uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DishMode {
    /// Heater disabled (`ALWAYS_OFF`).
    Off,
    /// The dish decides when to heat (`AUTO`).
    Auto,
}

impl DishMode {
    // [@ANCHOR: seplos_rs_dish_mode_name]
    /// Name used by the `starlink-dish` CLI.
    pub fn name(self) -> &'static str {
        match self {
            DishMode::Off => "off",
            DishMode::Auto => "auto",
        }
    }
}

// [@ANCHOR: seplos_rs_struct_heater_config]
/// Thresholds (percent) and timing (seconds).
#[derive(Debug, Clone, Copy)]
pub struct HeaterConfig {
    /// The policy is on. Off: no dish call is ever made.
    pub enabled: bool,
    /// `AUTO` at or above this state of charge.
    pub on_soc: f32,
    /// `AUTO` at or above this state of charge while charging in useful sun.
    pub on_charging_soc: f32,
    /// `OFF` below this state of charge.
    pub off_soc: f32,
    /// At most one mode change per this long.
    pub min_change_secs: u64,
    /// Wait after an emergency before calling the dish (it boots in about a minute).
    pub dish_boot_secs: u64,
    /// While `AUTO`, seconds between status samples (power) for the history.
    pub status_secs: u64,
}

impl Default for HeaterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            on_soc: 60.0,
            on_charging_soc: 50.0,
            off_soc: 45.0,
            min_change_secs: 600,
            dish_boot_secs: 120,
            status_secs: 300,
        }
    }
}

// [@ANCHOR: seplos_rs_struct_heater_action]
/// What the caller must do (off the poll loop), then report with [`Heater::set_done`] or [`Heater::status_done`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Set the dish snow-melt mode.
    Set(DishMode),
    /// Read the dish status and log its power.
    Status,
}

// [@ANCHOR: seplos_rs_struct_heater]
/// The heater policy state.
#[derive(Debug, Clone)]
pub struct Heater {
    cfg: HeaterConfig,
    want: DishMode,
    applied: Option<DishMode>,
    next_try: u64,
    fails: u32,
    quiet_until: u64,
    in_flight: bool,
    auto_since: Option<u64>,
    next_status: Option<u64>,
    last_tick: u64,
    /// Emergency seconds since the battery last read full while charging.
    uncounted_secs: u64,
}

impl Heater {
    /// A heater at `now`; nothing is known of the dish yet, so the first decision is always applied.
    pub fn new(cfg: HeaterConfig, now: u64) -> Self {
        Self {
            cfg,
            want: DishMode::Off,
            applied: None,
            next_try: now,
            fails: 0,
            quiet_until: now,
            in_flight: false,
            auto_since: None,
            next_status: None,
            last_tick: now,
            uncounted_secs: 0,
        }
    }

    /// The mode last applied to the dish, if known.
    pub fn applied(&self) -> Option<DishMode> {
        self.applied
    }

    /// The mode the policy wants.
    pub fn want(&self) -> DishMode {
        self.want
    }

    // [@ANCHOR: seplos_rs_heater_decide]
    /// The mode the battery calls for, given the current wish (the hysteresis).
    pub fn decide(cfg: &HeaterConfig, want: DishMode, r: &Reading) -> DishMode {
        let sunny_charge = r.clock_trusted && r.sun_up && r.charging;
        match want {
            DishMode::Off
                if r.soc >= cfg.on_soc || (sunny_charge && r.soc >= cfg.on_charging_soc) =>
            {
                DishMode::Auto
            }
            DishMode::Auto if r.soc < cfg.off_soc => DishMode::Off,
            m => m,
        }
    }

    // [@ANCHOR: seplos_rs_heater_tick]
    /// Advance to `now` with the latest battery reading. `emergency` is the controller being out
    /// of normal mode (the dish is cut or just coming back). Returns an action at most once at a
    /// time: nothing more is returned until the caller reports the result.
    pub fn tick(&mut self, now: u64, reading: Option<Reading>, emergency: bool) -> Option<Action> {
        if !self.cfg.enabled {
            return None;
        }
        let elapsed = now.saturating_sub(self.last_tick);
        self.last_tick = now;
        if emergency {
            self.uncounted_secs = self.uncounted_secs.saturating_add(elapsed);
            self.want = DishMode::Off;
            self.quiet_until = now + self.cfg.dish_boot_secs;
            return None;
        }
        if let Some(r) = reading {
            if r.charging && r.soc >= FULL_SOC_PERCENT {
                self.uncounted_secs = 0;
            }
            self.want = if self.uncounted_secs > STALE_SOC_SECS {
                DishMode::Off
            } else {
                Self::decide(&self.cfg, self.want, &r)
            };
        }
        if self.in_flight || now < self.quiet_until {
            return None;
        }
        if self.applied != Some(self.want) && now >= self.next_try {
            self.in_flight = true;
            return Some(Action::Set(self.want));
        }
        if self.next_status.is_some_and(|t| now >= t) {
            self.in_flight = true;
            return Some(Action::Status);
        }
        None
    }

    // [@ANCHOR: seplos_rs_heater_set_done]
    /// The caller's report on `Action::Set(mode)`. Returns the length in seconds of the heating
    /// period (time in `AUTO`) that this call ended, if it did.
    pub fn set_done(&mut self, mode: DishMode, ok: bool, now: u64) -> Option<u64> {
        self.in_flight = false;
        if !ok {
            self.fails = (self.fails + 1).min(16);
            let backoff = 60u64.saturating_mul(1 << (self.fails - 1).min(10));
            self.next_try = now + backoff.min(self.cfg.min_change_secs);
            return None;
        }
        self.fails = 0;
        let first = self.applied.is_none();
        self.applied = Some(mode);
        // The first call after a start only brings the dish in line, so it is not a change.
        self.next_try = if first {
            now
        } else {
            now + self.cfg.min_change_secs
        };
        self.next_status = Some(now + 60);
        match mode {
            DishMode::Auto => {
                self.auto_since.get_or_insert(now);
                None
            }
            DishMode::Off => self.auto_since.take().map(|t| now.saturating_sub(t)),
        }
    }

    // [@ANCHOR: seplos_rs_heater_status_done]
    /// The caller's report on `Action::Status`. Sampling continues only while `AUTO`.
    pub fn status_done(&mut self, now: u64) {
        self.in_flight = false;
        self.next_status =
            (self.applied == Some(DishMode::Auto)).then_some(now + self.cfg.status_secs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> HeaterConfig {
        HeaterConfig {
            enabled: true,
            ..HeaterConfig::default()
        }
    }

    fn rd(soc: f32, charging: bool, sun_up: bool) -> Reading {
        Reading {
            soc,
            charging,
            amps: if charging { 5.0 } else { -2.0 },
            clock_trusted: true,
            sun_up,
        }
    }

    // Tests [@ANCHOR: seplos_rs_dish_mode_name]
    #[test]
    fn mode_names_are_the_cli_words() {
        assert_eq!(
            (DishMode::Off.name(), DishMode::Auto.name()),
            ("off", "auto")
        );
    }

    // Tests [@ANCHOR: seplos_rs_heater_decide]
    #[test]
    fn thresholds_and_hysteresis() {
        let c = on();
        let d = |want, r| Heater::decide(&c, want, &r);
        assert_eq!(d(DishMode::Off, rd(60.0, false, false)), DishMode::Auto);
        assert_eq!(d(DishMode::Off, rd(59.9, false, true)), DishMode::Off);
        assert_eq!(d(DishMode::Off, rd(50.0, true, true)), DishMode::Auto);
        assert_eq!(d(DishMode::Off, rd(50.0, true, false)), DishMode::Off);
        assert_eq!(d(DishMode::Off, rd(50.0, false, true)), DishMode::Off);
        let mut untrusted = rd(55.0, true, true);
        untrusted.clock_trusted = false;
        assert_eq!(d(DishMode::Off, untrusted), DishMode::Off);
        // Once on, it stays on down to 45% whatever the sun does, and goes off below.
        assert_eq!(d(DishMode::Auto, rd(45.0, false, false)), DishMode::Auto);
        assert_eq!(d(DishMode::Auto, rd(44.9, true, true)), DishMode::Off);
        assert_eq!(d(DishMode::Off, rd(49.0, true, true)), DishMode::Off);
    }

    // Tests [@ANCHOR: seplos_rs_heater_tick]
    // Tests [@ANCHOR: seplos_rs_heater_set_done]
    // Tests [@ANCHOR: seplos_rs_heater_status_done]
    #[test]
    fn policy_off_never_calls_and_changes_are_rate_limited() {
        let mut off = Heater::new(HeaterConfig::default(), 0);
        for t in 0..100 {
            assert_eq!(off.tick(t * 10, Some(rd(90.0, true, true)), false), None);
        }
        let mut h = Heater::new(on(), 0);
        // The first decision is applied at once (Off: nothing known of the dish yet).
        assert_eq!(
            h.tick(0, Some(rd(55.0, false, false)), false),
            Some(Action::Set(DishMode::Off))
        );
        // Nothing more while the call is in flight.
        assert_eq!(h.tick(1, Some(rd(70.0, false, false)), false), None);
        assert_eq!(h.set_done(DishMode::Off, true, 2), None);
        // Wanted Auto now, but one change per 10 minutes (the first call was not counted).
        assert_eq!(
            h.tick(3, Some(rd(70.0, false, false)), false),
            Some(Action::Set(DishMode::Auto))
        );
        assert_eq!(h.set_done(DishMode::Auto, true, 4), None);
        assert_eq!(h.tick(10, Some(rd(40.0, false, false)), false), None);
        assert_eq!(h.want(), DishMode::Off);
        // The 60 s status sample comes first, then the change at 10 minutes.
        assert_eq!(
            h.tick(64, Some(rd(40.0, false, false)), false),
            Some(Action::Status)
        );
        h.status_done(65);
        assert_eq!(
            h.tick(365, Some(rd(40.0, false, false)), false),
            Some(Action::Status)
        );
        h.status_done(366);
        assert_eq!(h.tick(603, Some(rd(40.0, false, false)), false), None);
        assert_eq!(
            h.tick(604, Some(rd(40.0, false, false)), false),
            Some(Action::Set(DishMode::Off))
        );
        // The heating period it ended: 4 to 605 s.
        assert_eq!(h.set_done(DishMode::Off, true, 605), Some(601));
        assert_eq!(h.applied(), Some(DishMode::Off));
    }

    #[test]
    fn a_failed_call_is_retried_with_backoff_and_never_changes_the_applied_mode() {
        let mut h = Heater::new(on(), 0);
        let r = Some(rd(70.0, false, false));
        assert_eq!(h.tick(0, r, false), Some(Action::Set(DishMode::Auto)));
        let mut t = 0;
        let mut gaps = Vec::new();
        for _ in 0..6 {
            h.set_done(DishMode::Auto, false, t);
            assert_eq!(h.applied(), None);
            let mut next = t + 1;
            while h.tick(next, r, false).is_none() {
                next += 1;
            }
            gaps.push(next - t);
            t = next;
        }
        assert_eq!(gaps, [60, 120, 240, 480, 600, 600]);
        h.set_done(DishMode::Auto, true, t);
        assert_eq!(h.applied(), Some(DishMode::Auto));
    }

    // Tests [@ANCHOR: seplos_rs_heater_tick]
    #[test]
    fn a_long_emergency_keeps_the_heater_off_until_the_battery_is_full_again() {
        let mut h = Heater::new(on(), 0);
        let r = |soc, charging| Some(rd(soc, charging, true));
        // A day of emergency is still believed.
        assert_eq!(h.tick(STALE_SOC_SECS, r(70.0, false), true), None);
        h.tick(STALE_SOC_SECS + 200, r(70.0, false), false);
        assert_eq!(h.want(), DishMode::Auto);
        // Past it, adding up over separate emergencies, the reading is not.
        h.tick(STALE_SOC_SECS + 300, r(70.0, false), true);
        for reading in [r(70.0, true), r(95.0, false), r(89.0, true)] {
            h.tick(STALE_SOC_SECS + 500, reading, false);
            assert_eq!(h.want(), DishMode::Off, "{reading:?}");
        }
        h.tick(STALE_SOC_SECS + 600, r(90.0, true), false);
        assert_eq!(h.want(), DishMode::Auto);
    }

    #[test]
    fn an_emergency_blocks_calls_and_drops_the_wish_to_off() {
        let mut h = Heater::new(on(), 0);
        let r = Some(rd(80.0, true, true));
        assert_eq!(h.tick(0, r, false), Some(Action::Set(DishMode::Auto)));
        h.set_done(DishMode::Auto, true, 1);
        for t in 2..50 {
            assert_eq!(h.tick(t * 10, r, true), None);
        }
        assert_eq!(h.want(), DishMode::Off);
        // The dish gets its boot time after the emergency ends, then the Off call (the wish is
        // re-evaluated on the reading: 80% asks for Auto again, which is already applied).
        assert_eq!(h.tick(500 + 10, r, false), None);
        assert_eq!(h.want(), DishMode::Auto);
    }
}
