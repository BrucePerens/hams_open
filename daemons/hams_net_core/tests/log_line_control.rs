#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The station-ID log is one line per record; text from a peer cannot start another.
use hams_net_core::policy::log_line;

// Tests [@ANCHOR: hams_net_core_policy_log_line]
#[test]
fn a_callsign_with_a_line_break_or_control_character_gets_no_log_line() {
    for cs in [
        "W1AW\n2026-01-01T00:00:00Z K1ABC -> evil.example x",
        "W1\rAW",
        "W1\u{0}AW",
        "W1\u{1b}[2JAW",
        "A\u{85}B",
        "A\u{2028}B",
    ] {
        assert_eq!(log_line(0, cs, "site.example", "suite"), None, "{cs:?}");
    }
}

// Tests [@ANCHOR: hams_net_core_policy_log_line]
#[test]
fn a_host_or_suite_with_a_line_break_stays_on_one_line() {
    for (h, s) in [
        ("a.example\nforged", "x"),
        ("a.example", "x\r\ny"),
        ("a\u{0}b", "x"),
        ("a.example", "\u{1b}[31m"),
    ] {
        let l = log_line(0, "w1aw", h, s).unwrap();
        assert_eq!(l.matches('\n').count(), 1, "{l:?}");
        assert!(
            l.ends_with('\n') && !l.contains('\r') && !l.contains('\u{0}') && !l.contains('\u{1b}'),
            "{l:?}"
        );
    }
    assert_eq!(
        log_line(0, " w1aw ", "a.example", "TLS").unwrap(),
        "1970-01-01T00:00:00Z W1AW -> a.example TLS\n"
    );
}
