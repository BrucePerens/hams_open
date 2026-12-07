#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `parse_utc` on the `expires` field of a signed list: every string ends in a time or `None`, never a panic or a wrong time.
use hams_net_core::policy::format_utc;
use hams_net_core::signed_list::parse_utc;

// Tests [@ANCHOR: hams_net_core_signed_list_parse_utc]
#[test]
fn year_zero_in_january_or_february_is_refused_not_an_overflow() {
    for s in [
        "0000-01-01T00:00:00Z",
        "0000-02-28T00:00:00Z",
        "0000-12-31T23:59:59Z",
        "0001-01-01T00:00:00Z",
        "1969-12-31T23:59:59Z",
    ] {
        assert_eq!(parse_utc(s), None, "{s}");
    }
}

// Tests [@ANCHOR: hams_net_core_signed_list_parse_utc]
#[test]
fn only_digits_and_real_calendar_days_make_a_time() {
    for s in [
        "+026-12-07T14:47:17Z",
        "2026-+1-07T14:47:17Z",
        "2026-12-+7T14:47:17Z",
        "2026-12-07T+4:47:17Z",
        "2026-02-30T00:00:00Z",
        "2026-02-29T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-00-10T00:00:00Z",
        "2026-12-00T00:00:00Z",
    ] {
        assert_eq!(parse_utc(s), None, "{s}");
    }
    assert!(parse_utc("2024-02-29T00:00:00Z").is_some());
    assert!(parse_utc("2000-02-29T00:00:00Z").is_some());
    assert_eq!(parse_utc("1900-02-29T00:00:00Z"), None);
}

// Tests [@ANCHOR: hams_net_core_signed_list_parse_utc]
#[test]
fn parse_utc_inverts_format_utc_and_survives_random_text() {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    for _ in 0..5000 {
        let t = next() % 253_402_300_800;
        assert_eq!(parse_utc(&format_utc(t)), Some(t), "{t}");
    }
    let alphabet = b"0123456789-T:Z+ ";
    for _ in 0..20_000 {
        let mut s: Vec<u8> = b"2026-12-07T14:47:17Z".to_vec();
        for _ in 0..1 + next() % 4 {
            let i = (next() % s.len() as u64) as usize;
            s[i] = alphabet[(next() % alphabet.len() as u64) as usize];
        }
        if let Ok(s) = String::from_utf8(s) {
            let _ = parse_utc(&s);
        }
    }
}
