// SPDX-License-Identifier: AGPL-3.0-or-later
//! UTC time stamps from Unix seconds, without a date library.

/// Seconds since the Unix epoch, now, as a float (0 if the clock is before 1970).
// [@ANCHOR: vcr_utc_now]
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `(year, month, day, hour, minute, second)` of a Unix time in UTC (civil-from-days, proleptic Gregorian).
// [@ANCHOR: vcr_utc_civil]
pub fn civil(unix: f64) -> (i64, u32, u32, u32, u32, u32) {
    let secs = unix.floor() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        y,
        m,
        d,
        (rem / 3600) as u32,
        (rem % 3600 / 60) as u32,
        (rem % 60) as u32,
    )
}

/// Compact stamp for file names: `20261128T233005Z`.
// [@ANCHOR: vcr_utc_stamp]
pub fn stamp(unix: f64) -> String {
    let (y, mo, d, h, mi, s) = civil(unix);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// ISO 8601 with milliseconds: `2026-11-28T23:30:05.250Z`.
// [@ANCHOR: vcr_utc_iso]
pub fn iso(unix: f64) -> String {
    let (y, mo, d, h, mi, s) = civil(unix);
    let ms = ((unix - unix.floor()) * 1000.0).floor() as u32;
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}Z")
}

/// The UTC date: `2026-11-28` (the daily directory name).
// [@ANCHOR: vcr_utc_day]
pub fn day(unix: f64) -> String {
    let (y, mo, d, ..) = civil(unix);
    format!("{y:04}-{mo:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: vcr_utc_now]
    // Tests [@ANCHOR: vcr_utc_civil]
    // Tests [@ANCHOR: vcr_utc_stamp]
    // Tests [@ANCHOR: vcr_utc_iso]
    // Tests [@ANCHOR: vcr_utc_day]
    use super::*;

    #[test]
    fn known_instants_format_as_utc() {
        assert_eq!(civil(0.0), (1970, 1, 1, 0, 0, 0));
        // 2026-11-28T23:30:05Z
        let t = 1_795_908_605.25;
        assert_eq!(stamp(t), "20261128T233005Z");
        assert_eq!(iso(t), "2026-11-28T23:30:05.250Z");
        assert_eq!(day(t), "2026-11-28");
        // A leap day.
        assert_eq!(day(951_782_400.0), "2000-02-29");
        assert!(now() > 1_700_000_000.0);
    }
}
