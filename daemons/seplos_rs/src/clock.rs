// SPDX-License-Identifier: AGPL-3.0-or-later
//! Can the system clock be trusted? A Raspberry Pi can lose its time on a power cut, and the
//! sun-up decision is only as good as the clock. An untrusted clock is an emergency (see
//! [`crate::emergency`]).
//!
//! The clock is trusted when any of these holds:
//! * the OS reports it is NTP-synchronised;
//! * the installation has a battery-backed RTC (the operator says so with `--rtc-backed`), and
//!   the clock reads no earlier than the last time it was trusted; or
//! * this process saw an NTP sync, and that was less than `max_free_run` ago (the monotonic
//!   clock, not the wall clock, measures that, so a wall-clock jump cannot extend it).
//!
//! In every case the clock must also read later than the build floor and no earlier than the last
//! trusted time that was saved to disk; a clock that went backwards is wrong.

/// Earliest believable time: 2026-11-01T00:00:00Z. A clock before this has not been set.
pub const BUILD_FLOOR_UNIX: u64 = 1_793_491_200;

// [@ANCHOR: seplos_rs_type_evidence]
/// Everything the trust decision depends on.
#[derive(Debug, Clone, Copy)]
pub struct Evidence {
    /// Wall clock now, seconds since the Unix epoch.
    pub now_unix: u64,
    /// Does the OS report NTP synchronisation?
    pub ntp_synchronized: bool,
    /// Wall-clock time saved the last time the clock was trusted, if any.
    pub last_trusted_unix: Option<u64>,
    /// Monotonic seconds since this process last saw an NTP sync, if it has.
    pub secs_since_ntp_in_process: Option<u64>,
    /// The operator asserts a working battery-backed RTC.
    pub rtc_backed: bool,
    /// How long a past NTP sync is believed, in seconds.
    pub max_free_run_secs: u64,
}

// [@ANCHOR: seplos_rs_trusted]
/// Decide whether the clock can be trusted.
pub fn trusted(e: &Evidence) -> bool {
    if e.now_unix < BUILD_FLOOR_UNIX {
        return false;
    }
    let not_backwards = e.last_trusted_unix.is_none_or(|t| e.now_unix >= t);
    if !not_backwards {
        return false;
    }
    e.ntp_synchronized
        || (e.rtc_backed && e.last_trusted_unix.is_some())
        || e.secs_since_ntp_in_process
            .is_some_and(|s| s <= e.max_free_run_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Evidence {
        Evidence {
            now_unix: BUILD_FLOOR_UNIX + 1_000_000,
            ntp_synchronized: false,
            last_trusted_unix: Some(BUILD_FLOOR_UNIX + 900_000),
            secs_since_ntp_in_process: None,
            rtc_backed: false,
            max_free_run_secs: 7 * 86_400,
        }
    }

    #[test]
    fn nothing_vouching_for_the_clock_means_untrusted() {
        assert!(!trusted(&base()));
    }

    // Tests [@ANCHOR: seplos_rs_trusted]
    #[test]
    fn ntp_makes_it_trusted() {
        assert!(trusted(&Evidence {
            ntp_synchronized: true,
            ..base()
        }));
    }

    #[test]
    fn rtc_counts_only_when_asserted_and_a_trusted_time_is_on_file() {
        assert!(trusted(&Evidence {
            rtc_backed: true,
            ..base()
        }));
        assert!(!trusted(&Evidence {
            rtc_backed: true,
            last_trusted_unix: None,
            ..base()
        }));
    }

    #[test]
    fn free_run_after_ntp_expires() {
        assert!(trusted(&Evidence {
            secs_since_ntp_in_process: Some(86_400),
            ..base()
        }));
        assert!(!trusted(&Evidence {
            secs_since_ntp_in_process: Some(8 * 86_400),
            ..base()
        }));
    }

    #[test]
    fn a_clock_before_the_floor_or_behind_the_saved_time_is_never_trusted() {
        assert!(!trusted(&Evidence {
            now_unix: 1_000,
            ntp_synchronized: true,
            ..base()
        }));
        let b = base();
        let behind = Evidence {
            now_unix: b.last_trusted_unix.unwrap_or(0) - 1,
            ntp_synchronized: true,
            ..b
        };
        assert!(!trusted(&behind));
    }
}
