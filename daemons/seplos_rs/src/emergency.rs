// SPDX-License-Identifier: AGPL-3.0-or-later
//! The emergency-state machine.
//!
//! The battery **enters** an emergency when any of these holds:
//! * the clock cannot be trusted (see [`crate::clock`]); the sun position is then unknowable,
//! * the sun is up, the battery is not charging and it is not full (a full battery on float
//!   charge draws about 0 A, which is not a fault),
//! * the state of charge is at or below [`ENTER_SOC_PERCENT`].
//!
//! * the internet (hams.com) has been unreachable for 15 minutes ([`crate::link`]): snow on the
//!   Starlink dish or a broken dish.
//!
//! It **leaves** the emergency only when all of these hold at once: the clock is trusted, the sun
//! is up, the battery is charging or full, the state of charge has reached [`EXIT_SOC_PERCENT`] and
//! the Starlink reason is cleared (a probe reached hams.com).
//! Between 20 % and 30 % the state therefore sticks at whatever it was (hysteresis).

use crate::telemetry::Telemetry;

/// An emergency begins at or below this state of charge, in percent.
pub const ENTER_SOC_PERCENT: f32 = 20.0;
/// At or above this state of charge the battery counts as full: no charge current is expected.
pub const FULL_SOC_PERCENT: f32 = 90.0;
/// An emergency ends only once the state of charge is at or above this, in percent.
pub const EXIT_SOC_PERCENT: f32 = 30.0;

/// What the monitor knows about the world at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    /// Battery telemetry.
    pub telemetry: Telemetry,
    /// Whether the system clock can be trusted.
    pub clock_trusted: bool,
    /// Whether the sun is up at the installation. Meaningless when the clock is untrusted.
    pub sun_up: bool,
    /// Whether the battery counts as charging (current above the configured threshold).
    pub charging: bool,
    /// The Starlink reason is held: hams.com was unreachable for 15 minutes and no probe has since
    /// reached it. Cleared by the caller on a successful probe or when an emergency ends.
    pub starlink_down: bool,
}

/// Which enter conditions hold.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Reason {
    /// The clock cannot be trusted.
    pub clock_untrusted: bool,
    /// Sun up and not charging.
    pub not_charging_in_daylight: bool,
    /// State of charge at or below 20 %.
    pub low_charge: bool,
    /// hams.com unreachable for 15 minutes.
    pub starlink_down: bool,
}

impl Reason {
    // [@ANCHOR: seplos_rs_reason_as_string]
    /// Stable names joined with `+`, passed to the actions in `SEPLOS_REASON`.
    pub fn as_string(self) -> String {
        let mut parts = Vec::new();
        if self.clock_untrusted {
            parts.push("clock-untrusted");
        }
        if self.not_charging_in_daylight {
            parts.push("not-charging-in-daylight");
        }
        if self.low_charge {
            parts.push("low-charge");
        }
        if self.starlink_down {
            parts.push("starlink-down");
        }
        parts.join("+")
    }
}

/// Change of state caused by an observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    /// Went from normal to emergency.
    Entered(Reason),
    /// Went from emergency to normal.
    Exited,
}

/// Tracks whether the battery is in an emergency.
#[derive(Debug, Default, Clone, Copy)]
pub struct Monitor {
    in_emergency: bool,
    reasons: Reason,
}

/// The enter condition, as a reason if any part holds.
pub fn enter_reason(o: &Observation) -> Option<Reason> {
    let r = Reason {
        clock_untrusted: !o.clock_trusted,
        // With an untrusted clock the sun is unknown, so it is reported through the clock reason.
        not_charging_in_daylight: o.clock_trusted && o.sun_up && !o.charging && !full(o),
        low_charge: o.telemetry.state_of_charge <= ENTER_SOC_PERCENT,
        starlink_down: o.starlink_down,
    };
    (r.clock_untrusted || r.not_charging_in_daylight || r.low_charge || r.starlink_down)
        .then_some(r)
}

fn full(o: &Observation) -> bool {
    o.telemetry.state_of_charge >= FULL_SOC_PERCENT
}

/// The exit condition.
pub fn may_exit(o: &Observation) -> bool {
    !o.starlink_down
        && o.clock_trusted
        && o.sun_up
        && (o.charging || full(o))
        && o.telemetry.state_of_charge >= EXIT_SOC_PERCENT
}

impl Monitor {
    /// A monitor that starts in the normal state.
    pub fn new() -> Self {
        Self::default()
    }

    // [@ANCHOR: seplos_rs_monitor_resume]
    /// A monitor that starts in the state saved by a previous run: in an emergency when
    /// `in_emergency`, so the exit rule can end it and fire `Exited` once.
    pub fn resumed(in_emergency: bool) -> Self {
        Self {
            in_emergency,
            reasons: Reason::default(),
        }
    }

    /// Whether the battery is currently in an emergency.
    pub fn in_emergency(&self) -> bool {
        self.in_emergency
    }

    // [@ANCHOR: seplos_rs_monitor_reasons]
    /// Why the emergency is on: every reason seen since it began, with Starlink cleared once it is.
    pub fn reasons(&self) -> Reason {
        self.reasons
    }

    // [@ANCHOR: seplos_rs_monitor_reconcile]
    /// The periodic check against the real system. `system_in_emergency` says the emergency target
    /// is active. A monitor that believes all is normal while the system is in the emergency (a
    /// restart, a lost flag, a failed hook) either runs the end action now (`Exited`, the exit rule
    /// holds) or adopts the emergency so the exit rule ends it later.
    pub fn reconcile(&mut self, o: &Observation, system_in_emergency: bool) -> Option<Transition> {
        if self.in_emergency || !system_in_emergency {
            return None;
        }
        if may_exit(o) {
            return Some(Transition::Exited);
        }
        self.in_emergency = true;
        self.reasons = enter_reason(o).unwrap_or_default();
        None
    }

    // [@ANCHOR: seplos_rs_monitor_update]
    /// Feed one observation; returns the transition it caused, if any.
    pub fn update(&mut self, o: &Observation) -> Option<Transition> {
        if self.in_emergency {
            if may_exit(o) {
                self.in_emergency = false;
                self.reasons = Reason::default();
                return Some(Transition::Exited);
            }
            if let Some(r) = enter_reason(o) {
                self.reasons.clock_untrusted |= r.clock_untrusted;
                self.reasons.not_charging_in_daylight |= r.not_charging_in_daylight;
                self.reasons.low_charge |= r.low_charge;
            }
            self.reasons.starlink_down = o.starlink_down;
        } else if let Some(reason) = enter_reason(o) {
            self.in_emergency = true;
            self.reasons = reason;
            return Some(Transition::Entered(reason));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: seplos_rs_monitor_resume]
    #[test]
    fn resumed_emergency_ends_once_when_the_exit_rule_holds() {
        let mut m = Monitor::resumed(true);
        assert!(m.in_emergency());
        let bad = Observation {
            telemetry: crate::telemetry::Telemetry {
                current_amps: 5.0,
                voltage: 52.0,
                state_of_charge: 25.0,
            },
            sun_up: true,
            charging: true,
            clock_trusted: true,
            starlink_down: false,
        };
        assert_eq!(m.update(&bad), None);
        let good = Observation {
            telemetry: crate::telemetry::Telemetry {
                state_of_charge: 40.0,
                ..bad.telemetry
            },
            ..bad
        };
        assert_eq!(m.update(&good), Some(Transition::Exited));
        assert_eq!(m.update(&good), None);
        assert!(!Monitor::resumed(false).in_emergency());
    }

    fn obs(soc: f32, sun_up: bool, charging: bool) -> Observation {
        Observation {
            telemetry: Telemetry {
                current_amps: if charging { 10.0 } else { -2.0 },
                voltage: 52.0,
                state_of_charge: soc,
            },
            clock_trusted: true,
            sun_up,
            charging,
            starlink_down: false,
        }
    }

    fn reason(m: Option<Transition>) -> Option<String> {
        match m {
            Some(Transition::Entered(r)) => Some(r.as_string()),
            _ => None,
        }
    }

    #[test]
    fn night_discharging_above_twenty_is_normal() {
        let mut m = Monitor::new();
        assert_eq!(m.update(&obs(80.0, false, false)), None);
        assert!(!m.in_emergency());
    }

    #[test]
    fn daylight_without_charging_is_an_emergency() {
        let mut m = Monitor::new();
        assert_eq!(
            reason(m.update(&obs(80.0, true, false))).as_deref(),
            Some("not-charging-in-daylight")
        );
    }

    #[test]
    fn twenty_percent_is_an_emergency_at_night() {
        let mut m = Monitor::new();
        assert_eq!(
            reason(m.update(&obs(20.0, false, false))).as_deref(),
            Some("low-charge")
        );
        let mut m = Monitor::new();
        assert_eq!(m.update(&obs(20.1, false, false)), None);
    }

    // Tests [@ANCHOR: seplos_rs_reason_as_string]
    #[test]
    fn reasons_are_reported_together() {
        let mut m = Monitor::new();
        assert_eq!(
            reason(m.update(&obs(10.0, true, false))).as_deref(),
            Some("not-charging-in-daylight+low-charge")
        );
    }

    #[test]
    fn untrusted_clock_is_an_emergency_even_when_everything_else_is_fine() {
        let mut m = Monitor::new();
        let mut o = obs(90.0, true, true);
        o.clock_trusted = false;
        assert_eq!(reason(m.update(&o)).as_deref(), Some("clock-untrusted"));
    }

    #[test]
    fn untrusted_clock_blocks_exit() {
        let mut m = Monitor::new();
        let mut o = obs(90.0, true, true);
        o.clock_trusted = false;
        m.update(&o);
        assert_eq!(m.update(&o), None);
        o.clock_trusted = true;
        assert_eq!(m.update(&o), Some(Transition::Exited));
    }

    // Tests [@ANCHOR: seplos_rs_monitor_update]
    #[test]
    fn action_fires_once_not_on_every_observation() {
        let mut m = Monitor::new();
        assert!(m.update(&obs(15.0, false, false)).is_some());
        assert_eq!(m.update(&obs(14.0, false, false)), None);
        assert_eq!(m.update(&obs(13.0, true, false)), None);
    }

    #[test]
    fn exit_needs_sun_charging_and_thirty_percent() {
        let mut m = Monitor::new();
        m.update(&obs(15.0, false, false));
        assert_eq!(
            m.update(&obs(35.0, false, true)),
            None,
            "charging at night is not enough"
        );
        assert_eq!(
            m.update(&obs(35.0, true, false)),
            None,
            "sun without charging is not enough"
        );
        assert_eq!(
            m.update(&obs(29.9, true, true)),
            None,
            "below 30% is not enough"
        );
        assert_eq!(m.update(&obs(30.0, true, true)), Some(Transition::Exited));
        assert!(!m.in_emergency());
    }

    #[test]
    fn between_twenty_and_thirty_percent_the_state_sticks() {
        let mut m = Monitor::new();
        assert_eq!(m.update(&obs(25.0, true, true)), None);
        let mut m = Monitor::new();
        m.update(&obs(19.0, true, true));
        assert_eq!(m.update(&obs(25.0, true, true)), None);
        assert!(m.in_emergency());
    }

    #[test]
    fn full_battery_on_float_is_not_an_emergency_in_daylight() {
        let mut m = Monitor::new();
        assert_eq!(m.update(&obs(93.4, true, false)), None);
        assert_eq!(m.update(&obs(90.0, true, false)), None);
        assert!(reason(m.update(&obs(89.9, true, false))).is_some());
    }

    #[test]
    fn full_battery_exits_without_charge_current_and_does_not_flap() {
        let mut m = Monitor::new();
        m.update(&obs(15.0, false, false));
        assert_eq!(m.update(&obs(93.0, true, false)), Some(Transition::Exited));
        // Float current wobbling between 0 and 0.76 A changes nothing.
        assert_eq!(m.update(&obs(93.0, true, true)), None);
        assert_eq!(m.update(&obs(93.0, true, false)), None);
        assert!(!m.in_emergency());
    }

    #[test]
    fn can_re_enter_after_exit() {
        let mut m = Monitor::new();
        m.update(&obs(10.0, false, false));
        m.update(&obs(40.0, true, true));
        assert_eq!(
            reason(m.update(&obs(40.0, true, false))).as_deref(),
            Some("not-charging-in-daylight")
        );
    }

    fn down(mut o: Observation) -> Observation {
        o.starlink_down = true;
        o
    }

    // Tests [@ANCHOR: seplos_rs_monitor_update]
    #[test]
    fn starlink_down_is_an_emergency_even_with_a_good_battery() {
        let mut m = Monitor::new();
        assert_eq!(
            reason(m.update(&down(obs(95.0, true, true)))).as_deref(),
            Some("starlink-down")
        );
    }

    // Tests [@ANCHOR: seplos_rs_monitor_update]
    #[test]
    fn a_charging_battery_cannot_end_a_starlink_emergency() {
        let mut m = Monitor::new();
        m.update(&down(obs(50.0, true, true)));
        assert_eq!(m.update(&down(obs(95.0, true, true))), None);
        assert!(m.in_emergency());
        assert_eq!(m.update(&obs(95.0, true, true)), Some(Transition::Exited));
    }

    // Tests [@ANCHOR: seplos_rs_monitor_update]
    #[test]
    fn starlink_recovery_cannot_end_a_low_battery_emergency() {
        let mut m = Monitor::new();
        m.update(&down(obs(10.0, true, true)));
        assert_eq!(m.update(&obs(12.0, true, true)), None);
        assert!(m.in_emergency());
        assert_eq!(m.update(&obs(31.0, true, true)), Some(Transition::Exited));
    }

    // Tests [@ANCHOR: seplos_rs_monitor_reasons]
    #[test]
    fn reasons_accumulate_and_starlink_clears_alone() {
        let mut m = Monitor::new();
        m.update(&down(obs(50.0, true, true)));
        assert!(m.reasons().starlink_down && !m.reasons().low_charge);
        m.update(&down(obs(15.0, true, true)));
        assert!(m.reasons().starlink_down && m.reasons().low_charge);
        m.update(&obs(15.0, true, true));
        assert!(!m.reasons().starlink_down && m.reasons().low_charge);
        m.update(&obs(35.0, true, true));
        assert_eq!(m.reasons(), Reason::default());
    }

    // Tests [@ANCHOR: seplos_rs_monitor_reconcile]
    #[test]
    fn reconcile_ends_a_forgotten_emergency_when_the_exit_rule_holds() {
        let mut m = Monitor::new();
        assert_eq!(m.reconcile(&obs(80.0, true, true), false), None);
        assert_eq!(
            m.reconcile(&obs(80.0, true, true), true),
            Some(Transition::Exited)
        );
        assert!(!m.in_emergency());
    }

    // Tests [@ANCHOR: seplos_rs_monitor_reconcile]
    #[test]
    fn reconcile_adopts_an_emergency_the_exit_rule_does_not_end() {
        let mut m = Monitor::new();
        assert_eq!(m.reconcile(&obs(25.0, true, true), true), None);
        assert!(m.in_emergency());
        assert_eq!(m.update(&obs(35.0, true, true)), Some(Transition::Exited));
        // Starlink still down: do not end it either.
        let mut m = Monitor::new();
        assert_eq!(m.reconcile(&down(obs(80.0, true, true)), true), None);
        assert!(m.in_emergency() && m.reasons().starlink_down);
        // Already in an emergency: nothing to reconcile.
        assert_eq!(m.reconcile(&obs(80.0, true, true), true), None);
    }
}
