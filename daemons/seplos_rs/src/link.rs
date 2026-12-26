// SPDX-License-Identifier: AGPL-3.0-or-later
//! Internet reachability, as the Starlink-down emergency reason needs it.
//!
//! The caller checks hams.com now and then and tells [`Link`] each result; the link counts as down
//! once no check has succeeded for the threshold (15 minutes). Times are monotonic seconds.

// [@ANCHOR: seplos_rs_type_link]
/// When the internet (hams.com) last answered.
#[derive(Debug, Clone, Copy)]
pub struct Link {
    last_ok: u64,
    down_after: u64,
}

impl Link {
    /// A link believed up at `now`, down after `down_after` seconds without a successful check.
    pub fn new(now: u64, down_after: u64) -> Self {
        Self {
            last_ok: now,
            down_after,
        }
    }

    // [@ANCHOR: seplos_rs_link_record]
    /// Note one check result; a success restarts the countdown, a failure changes nothing.
    pub fn record(&mut self, now: u64, ok: bool) {
        if ok {
            self.last_ok = now;
        }
    }

    // [@ANCHOR: seplos_rs_link_down]
    /// True once no check has succeeded for the threshold.
    pub fn down(&self, now: u64) -> bool {
        now.saturating_sub(self.last_ok) >= self.down_after
    }

    // [@ANCHOR: seplos_rs_link_reset]
    /// Start the countdown afresh (the network was just powered back on).
    pub fn reset(&mut self, now: u64) {
        self.last_ok = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: seplos_rs_link_down]
    // Tests [@ANCHOR: seplos_rs_link_record]
    #[test]
    fn down_after_fifteen_minutes_of_failures_and_a_success_restarts_it() {
        let mut l = Link::new(0, 900);
        for t in (60..900).step_by(60) {
            l.record(t, false);
            assert!(!l.down(t));
        }
        l.record(900, false);
        assert!(l.down(900));
        l.record(960, true);
        assert!(!l.down(960));
        assert!(!l.down(1859));
        assert!(l.down(1860));
    }

    // Tests [@ANCHOR: seplos_rs_link_reset]
    #[test]
    fn reset_restarts_the_countdown() {
        let mut l = Link::new(0, 900);
        assert!(l.down(5000));
        l.reset(5000);
        assert!(!l.down(5899));
        assert!(l.down(5900));
    }
}
