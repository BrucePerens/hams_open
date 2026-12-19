// SPDX-License-Identifier: AGPL-3.0-or-later
//! Is the sun up? Solar elevation from the NOAA low-precision algorithm, accurate to about a
//! hundredth of a degree, far finer than this monitor needs.

// [@ANCHOR: seplos_rs_sun_elevation]
/// Solar elevation in degrees (no refraction) at `unix_secs`, for latitude/longitude in degrees
/// (north and east positive).
pub fn elevation_deg(unix_secs: f64, latitude: f64, longitude: f64) -> f64 {
    let jd = unix_secs / 86_400.0 + 2_440_587.5;
    let t = (jd - 2_451_545.0) / 36_525.0; // Julian centuries from J2000
    let l0 = (280.46646 + t * (36_000.769_83 + t * 0.000_303_2)).rem_euclid(360.0);
    let m = 357.52911 + t * (35_999.050_29 - 0.000_153_7 * t);
    let mr = m.to_radians();
    let e = 0.016_708_634 - t * (0.000_042_037 + 0.000_000_126_7 * t);
    let c = mr.sin() * (1.914_602 - t * (0.004_817 + 0.000_014 * t))
        + (2.0 * mr).sin() * (0.019_993 - 0.000_101 * t)
        + (3.0 * mr).sin() * 0.000_289;
    let true_long = l0 + c;
    let omega = 125.04 - 1934.136 * t;
    let app_long = (true_long - 0.00569 - 0.00478 * omega.to_radians().sin()).to_radians();
    let mean_obliq =
        23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.00059 - t * 0.001_813))) / 60.0) / 60.0;
    let obliq = (mean_obliq + 0.00256 * omega.to_radians().cos()).to_radians();
    let decl = (obliq.sin() * app_long.sin()).asin();
    let y = (obliq / 2.0).tan().powi(2);
    let l0r = l0.to_radians();
    // Equation of time, minutes.
    let eq_time = 4.0
        * (y * (2.0 * l0r).sin() - 2.0 * e * mr.sin() + 4.0 * e * y * mr.sin() * (2.0 * l0r).cos()
            - 0.5 * y * y * (4.0 * l0r).sin()
            - 1.25 * e * e * (2.0 * mr).sin())
        .to_degrees();
    let utc_minutes = (unix_secs.rem_euclid(86_400.0)) / 60.0;
    let true_solar_minutes = (utc_minutes + eq_time + 4.0 * longitude).rem_euclid(1440.0);
    let hour_angle = (true_solar_minutes / 4.0 - 180.0).to_radians();
    let lat = latitude.to_radians();
    (lat.sin() * decl.sin() + lat.cos() * decl.cos() * hour_angle.cos())
        .asin()
        .to_degrees()
}

/// The sun is "up" once its centre is above this elevation: the conventional sunrise/sunset
/// figure, which allows for atmospheric refraction and the solar radius.
pub const SUNRISE_ELEVATION_DEG: f64 = -0.833;

/// The sun is "useful" above this elevation: below it the panels cannot be expected to out-produce
/// the site load (a valley, terrain, snow and a low winter sun keep them idle for hours after
/// geometric sunrise; on 2026-12-19 Macdoel went dark at sunrise with the battery at 69%).
pub const USEFUL_SUN_ELEVATION_DEG: f64 = 15.0;

// [@ANCHOR: seplos_rs_sun_useful]
/// True if the sun is above [`USEFUL_SUN_ELEVATION_DEG`] at `unix_secs` at the given place.
pub fn is_useful(unix_secs: f64, latitude: f64, longitude: f64) -> bool {
    elevation_deg(unix_secs, latitude, longitude) > USEFUL_SUN_ELEVATION_DEG
}

// [@ANCHOR: seplos_rs_sun_reading]
/// The `sun_up` of a battery reading: the useful sun, and only with a trusted clock.
pub fn reading_sun_up(trusted: bool, unix_secs: f64, latitude: f64, longitude: f64) -> bool {
    trusted && is_useful(unix_secs, latitude, longitude)
}

/// True if the sun is up (geometric sunrise) at `unix_secs` at the given place.
pub fn is_up(unix_secs: f64, latitude: f64, longitude: f64) -> bool {
    elevation_deg(unix_secs, latitude, longitude) > SUNRISE_ELEVATION_DEG
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2024-03-20 12:07 UTC, near the March equinox, sun overhead at (0, 0).
    const EQUINOX_NOON: f64 = 1_710_936_420.0;

    // Tests [@ANCHOR: seplos_rs_sun_elevation]
    #[test]
    fn overhead_at_equinox_noon_on_the_equator() {
        assert!(elevation_deg(EQUINOX_NOON, 0.0, 0.0) > 88.0);
    }

    // Tests [@ANCHOR: seplos_rs_sun_useful]
    #[test]
    fn useful_sun_at_macdoel_on_2026_12_19() {
        // 2026-12-19 00:00 UTC = 1_797_638_400; sunrise ~15:30 UTC, 15 degrees ~2 h later, peak ~24.7.
        let day = 1_797_638_400.0;
        let (lat, lon) = (41.83, -121.92);
        assert!(is_up(day + 15.6 * 3600.0, lat, lon));
        assert!(!is_useful(day + 15.6 * 3600.0, lat, lon));
        assert!(!is_useful(day + 16.5 * 3600.0, lat, lon));
        assert!(is_useful(day + 20.0 * 3600.0, lat, lon));
        assert!(!is_useful(day + 12.0 * 3600.0, lat, lon));
        let peak = elevation_deg(day + 20.0 * 3600.0, lat, lon);
        assert!((23.0..26.0).contains(&peak), "peak {peak}");
    }

    // Tests [@ANCHOR: seplos_rs_sun_reading]
    #[test]
    fn reading_sun_flag_uses_the_useful_threshold_not_sunrise() {
        let day = 1_797_638_400.0;
        let (lat, lon) = (41.83, -121.92);
        let at = |deg: f64| {
            // first second after 15:00 UTC with elevation above `deg`
            let mut t = day + 15.0 * 3600.0;
            while elevation_deg(t, lat, lon) <= deg {
                t += 1.0;
            }
            t
        };
        let sunrise = at(SUNRISE_ELEVATION_DEG); // just above geometric sunrise
        let five = at(5.0);
        assert!(is_up(sunrise, lat, lon), "old rule: up at sunrise");
        assert!(!reading_sun_up(true, sunrise, lat, lon), "sunrise");
        assert!(elevation_deg(five, lat, lon) < 5.5);
        assert!(!reading_sun_up(true, five, lat, lon), "5 degrees");
        let fifteen = at(USEFUL_SUN_ELEVATION_DEG);
        assert!(
            !reading_sun_up(true, fifteen - 2.0, lat, lon),
            "just below 15"
        );
        assert!(elevation_deg(fifteen - 1.0, lat, lon) <= 15.0);
        assert!(reading_sun_up(true, fifteen, lat, lon), "just above 15");
        assert!(reading_sun_up(true, fifteen + 3600.0, lat, lon), "later");
        assert!(
            !reading_sun_up(false, fifteen + 3600.0, lat, lon),
            "untrusted clock"
        );
        eprintln!("15 deg at {:.2} h UTC", (fifteen - day) / 3600.0);
    }

    #[test]
    fn below_the_horizon_twelve_hours_later() {
        assert!(elevation_deg(EQUINOX_NOON + 43_200.0, 0.0, 0.0) < -85.0);
        assert!(!is_up(EQUINOX_NOON + 43_200.0, 0.0, 0.0));
    }

    #[test]
    fn summer_solstice_noon_in_california() {
        // 2024-06-20 20:00 UTC is about 1 pm PDT near 37.8 N, 122.4 W: elevation ~ 75 degrees.
        let e = elevation_deg(1_718_913_600.0, 37.8, -122.4);
        assert!((70.0..78.0).contains(&e), "elevation {e}");
    }

    #[test]
    fn midnight_in_california_is_dark_and_polar_summer_is_not() {
        // 2024-06-21 08:00 UTC is 1 am PDT.
        assert!(!is_up(1_718_956_800.0, 37.8, -122.4));
        // Midnight sun at 80 N around the June solstice.
        assert!(is_up(1_718_956_800.0, 80.0, 0.0));
    }
}
