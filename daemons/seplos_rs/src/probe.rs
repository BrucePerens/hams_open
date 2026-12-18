// SPDX-License-Identifier: AGPL-3.0-or-later
//! Probe windows during an emergency.
//!
//! In an emergency the user's action may switch the network (the Starlink dish) off to save power.
//! Then the Pi can never get NTP and so can never regain a trusted clock, and nobody learns whether
//! snow on the dish has melted. So every `interval` the monitor runs a "probe start" command to
//! bring the network up, and `duration` later a "probe end" command to put it back.

/// What the caller must do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeAction {
    /// Bring the network up.
    Start,
    /// Put the network back to its emergency state.
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle { since: u64 },
    Probing { started: u64 },
}

/// Schedules probe windows. Times are monotonic seconds supplied by the caller.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    interval: u64,
    duration: u64,
    state: Option<State>,
}

impl Probe {
    /// A schedule that probes every `interval_secs` for `duration_secs`.
    pub fn new(interval_secs: u64, duration_secs: u64) -> Self {
        Self {
            interval: interval_secs,
            duration: duration_secs,
            state: None,
        }
    }

    /// Change the time between windows (the Starlink recheck is rarer than the clock probe).
    pub fn set_interval(&mut self, interval_secs: u64) {
        self.interval = interval_secs;
    }

    /// True while a probe window is open.
    pub fn probing(&self) -> bool {
        matches!(self.state, Some(State::Probing { .. }))
    }

    // [@ANCHOR: seplos_rs_probe_tick]
    /// Advance the schedule. Leaving the emergency closes any open window silently: the exit
    /// action is responsible for restoring the network. A new window opens only when `may_open`
    /// (the Starlink recheck waits for daylight charging); the wait is not lost meanwhile.
    pub fn tick(&mut self, now: u64, in_emergency: bool, may_open: bool) -> Option<ProbeAction> {
        if !in_emergency {
            self.state = None;
            return None;
        }
        match self.state {
            None => {
                self.state = Some(State::Idle { since: now });
                None
            }
            Some(State::Idle { since })
                if may_open && now.saturating_sub(since) >= self.interval =>
            {
                self.state = Some(State::Probing { started: now });
                Some(ProbeAction::Start)
            }
            Some(State::Probing { started }) if now.saturating_sub(started) >= self.duration => {
                self.state = Some(State::Idle { since: now });
                Some(ProbeAction::End)
            }
            Some(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: seplos_rs_probe_tick]
    #[test]
    fn first_probe_comes_one_interval_after_the_emergency_begins() {
        let mut p = Probe::new(3600, 600);
        assert_eq!(p.tick(0, true, true), None);
        assert_eq!(p.tick(3599, true, true), None);
        assert_eq!(p.tick(3600, true, true), Some(ProbeAction::Start));
        assert!(p.probing());
    }

    #[test]
    fn window_closes_after_its_duration_then_waits_a_full_interval() {
        let mut p = Probe::new(3600, 600);
        p.tick(0, true, true);
        p.tick(3600, true, true);
        assert_eq!(p.tick(4199, true, true), None);
        assert_eq!(p.tick(4200, true, true), Some(ProbeAction::End));
        assert_eq!(p.tick(7799, true, true), None);
        assert_eq!(p.tick(7800, true, true), Some(ProbeAction::Start));
    }

    // Tests [@ANCHOR: seplos_rs_probe_tick]
    #[test]
    fn a_window_waits_until_it_may_open_and_the_interval_can_change() {
        let mut p = Probe::new(3600, 600);
        p.tick(0, true, false);
        assert_eq!(p.tick(5000, true, false), None);
        assert_eq!(p.tick(5001, true, true), Some(ProbeAction::Start));
        p.tick(5700, true, false);
        p.set_interval(100);
        assert_eq!(p.tick(5800, true, false), None);
        assert_eq!(p.tick(5801, true, true), Some(ProbeAction::Start));
    }

    #[test]
    fn leaving_the_emergency_cancels_without_an_end_action() {
        let mut p = Probe::new(3600, 600);
        p.tick(0, true, true);
        p.tick(3600, true, true);
        assert_eq!(p.tick(3700, false, true), None);
        assert!(!p.probing());
        // A later emergency starts a fresh interval.
        assert_eq!(p.tick(5000, true, true), None);
        assert_eq!(p.tick(8600, true, true), Some(ProbeAction::Start));
    }
}
