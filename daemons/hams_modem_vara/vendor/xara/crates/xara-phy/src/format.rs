// SPDX-License-Identifier: AGPL-3.0-or-later
//! Which on-air format a VARA station speaks, chosen per object (modulator, receiver, codebook, session) instead of
//! for the whole process.
//!
//! VARA HF 4.9.1 and FM 4.4.1 (both 2026-11-04) switch to a second format on 1 January 2027, local time: other
//! interleaver and turbo tables, other training phasors (HF), and control codebooks seeded with shifted call keys.
//! 4.9.2 / 4.4.2 (2026-11-19) and every later build stay on the legacy format, so after New Year both formats are on
//! the air.  The 2027 tables are not generated from a seed: they are loaded from a 4.9.1 / 4.4.1 folder
//! (`hf::load_2027_tables`, `fm::code::load_2027_tables`).  The control-code key shifts need no files.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    /// Every VARA build before 2027, and 4.9.2+ / 4.4.2+ after it.
    #[default]
    Legacy,
    /// VARA HF 4.9.1 / FM 4.4.1 from 1 January 2027 (or a named keying loaded in its place).
    Y2027,
}

impl Format {
    pub const ALL: [Format; 2] = [Format::Legacy, Format::Y2027];

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// The earliest local New Year is at UTC+14: from then on a 4.9.1 / 4.4.1 station somewhere may have switched.
const EARLIEST_ZONE_SECS: i64 = 14 * 3600;

/// The year it is somewhere on Earth at `unix_secs`: the year in the furthest-ahead time zone (UTC+14).
pub fn earliest_local_year(unix_secs: i64) -> i64 {
    let days = (unix_secs + EARLIEST_ZONE_SECS).div_euclid(86_400);
    // civil-from-days (Howard Hinnant), proleptic Gregorian
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let m = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(m >= 10)
}

/// The formats a station listens for and calls with at `unix_secs`, most likely first.  Before 2027 nothing on the air
/// speaks the 2027 format.  From then on most stations still speak legacy (4.9.0 and older, 4.9.2 and newer), so it
/// comes first, and 2027 is added when its tables are loaded (`have_2027`).
pub fn expected_at(unix_secs: i64, have_2027: bool) -> Vec<Format> {
    if have_2027 && earliest_local_year(unix_secs) >= 2027 { Format::ALL.to_vec() } else { vec![Format::Legacy] }
}

/// `expected_at` for the system clock.
pub fn expected_now(have_2027: bool) -> Vec<Format> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    expected_at(now, have_2027)
}

/// SHA-256 of VARA HF 4.9.1's 2027 table files (NMS air interface specification, Table 25).
pub const HF_2027_DIGESTS: [(&str, &str); 5] = [
    ("Binary1.dat", "2a6778f7b7c87907c3f7237289423b66cfe88c64464667b15a3338278bbcec55"),
    ("Binary2.dat", "f367d7e5addfe8da3385d383998afc5f5bb1a43cc17589941fc11ddd1d0afd26"),
    ("Binary3.dat", "f72b321587f47142cdd45b605cf3de64f5aa961c52193fe22b520dc5ab3ac260"),
    ("Mod1.dat", "4e69cd7aebb0db45984409717d1d67dfc9257526fa6309bc86ad3dfaf40f4452"),
    ("Mod2.dat", "0887fa3e0deba8c5e65d2dcb6cc79f7fe9e8e213ceb4716e375e557068e8ad79"),
];

/// SHA-256 of VARA FM 4.4.1's 2027 table files (the same table).
pub const FM_2027_DIGESTS: [(&str, &str); 2] = [
    ("Binary1.dat", "e1401d2362282dc0503a17f1517101b4ca150db8bf61a083ecb2eca7f70e2096"),
    ("Binary2.dat", "b2c2f496b636c764ba6b18c44f50a4cf20723b2d3daf0b97a78923410a45a3a3"),
];

/// Checks the files of a VARA 4.9.1 (`fm` false) or 4.4.1 (`fm` true) folder against the published digests.  The error names
/// the first file that is missing or differs, with both digests.
pub fn verify_2027_files(dir: &std::path::Path, fm: bool) -> Result<(), String> {
    let list: &[(&str, &str)] = if fm { &FM_2027_DIGESTS } else { &HF_2027_DIGESTS };
    for (name, want) in list {
        let p = dir.join(name);
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let got = xara_testkit::sha256::hex(&bytes);
        if got != *want {
            return Err(format!(
                "{}: SHA-256 {got} is not the {} of VARA {} 4.{}.1 ({want})",
                p.display(),
                name,
                if fm { "FM" } else { "HF" },
                if fm { 4 } else { 9 }
            ));
        }
    }
    Ok(())
}

/// Loads an operator's VARA 2027 table folder when there is one, and says whether the 2027 format can now be spoken (the
/// `have_2027` of `expected_now`).  `None` or a folder that is not there changes nothing.  An HF folder (it holds `Mod1.dat`)
/// or an FM folder is checked against the published digests first; a file that does not match refuses the folder, with a
/// line on stderr saying which file.  A named keying folder (`xara-keying.txt`) is the group's own tables and is not checked.
pub fn load_optional_2027(dir: Option<&std::path::Path>) -> bool {
    let Some(dir) = dir.filter(|d| d.is_dir()) else { return false };
    let fm = !dir.join("Mod1.dat").exists();
    let keyed = dir.join(crate::keying::INFO_FILE).exists();
    let loaded = (if keyed { Ok(()) } else { verify_2027_files(dir, fm) })
        .and_then(|()| if fm { crate::fm::code::load_2027_tables(dir) } else { crate::hf::load_2027_tables(dir) });
    match loaded {
        Ok(()) => true,
        // a second call for the same kind finds the set already loaded: the format can be spoken
        Err(e) if e.contains("already loaded") => true,
        Err(e) => {
            eprintln!("xara: 2027 tables refused, speaking the legacy format only: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2027-01-01 00:00:00 UTC
    const NY_UTC: i64 = 1_798_761_600;

    #[test]
    fn year_in_the_earliest_zone() {
        assert_eq!(earliest_local_year(0), 1970);
        assert_eq!(earliest_local_year(NY_UTC - EARLIEST_ZONE_SECS - 1), 2026);
        assert_eq!(earliest_local_year(NY_UTC - EARLIEST_ZONE_SECS), 2027);
        assert_eq!(earliest_local_year(951_782_400), 2000); // 2000-02-29
    }

    #[test]
    fn legacy_only_before_new_year_or_without_tables() {
        assert_eq!(expected_at(NY_UTC - 86_400, true), [Format::Legacy]);
        assert_eq!(expected_at(NY_UTC + 86_400, false), [Format::Legacy]);
        assert_eq!(expected_at(NY_UTC, true), [Format::Legacy, Format::Y2027]);
        // a station at UTC+14 is already in 2027 ten hours before UTC midnight
        assert_eq!(expected_at(NY_UTC - 10 * 3600, true), [Format::Legacy, Format::Y2027]);
    }
}
