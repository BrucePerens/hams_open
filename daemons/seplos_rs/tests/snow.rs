// SPDX-License-Identifier: AGPL-3.0-or-later
//! Physical scenarios for the daylight test: the real cloud pattern of 2026-12-19 must never cut
//! the site, and a multi-day snow cover on the panels must keep the battery healthy.
//!
//! The battery is modelled from the net current: 100 Ah at 52 V (5.2 kWh; an assumption, the
//! README gives no capacity) and a 90 W site load (1.73 A) that is off in an emergency, leaving
//! at most 25 W (0.48 A; an upper bound, unmeasured: Pi, 48-12 V converter, relay box with two
//! relays energized, switch, Victron standby, LEDs). The BMS reports 0.00 A below about 0.48 A
//! and so, as modelled here, does not count that draw: the battery's true charge and the charge
//! the BMS reports (which is all the controller sees) are kept apart. The sun is the real sun at Macdoel (41.83 N, 121.92 W) in December.

use seplos_rs::emergency::{Config, Controller, Hook, Reading, World};
use seplos_rs::sun;

const H: u64 = 3600;
const VOLTS: f64 = 52.0;
const AH: f64 = 100.0;
const LOAD_AMPS: f64 = 90.0 / VOLTS;
const EMERGENCY_AMPS: f64 = 25.0 / VOLTS;
/// The BMS reads 0.00 A below this. Just above the emergency draw: the worst case.
const DEADBAND_AMPS: f64 = 0.5;
/// 2026-12-19 00:00 UTC.
const DAY0: f64 = 1_797_638_400.0;

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Plant {
    sys: bool,
}
impl World for Plant {
    fn net_ok(&mut self) -> bool {
        true
    }
    fn system_in_emergency(&mut self) -> Option<bool> {
        Some(self.sys)
    }
}

fn reading(soc: f64, amps: f64, sun_up: bool) -> Reading {
    Reading {
        soc: soc as f32,
        charging: amps > 0.5,
        amps: amps as f32,
        clock_trusted: true,
        sun_up,
    }
}

/// The recorded net battery current (A) at 5-minute samples, load on, clouds passing.
const CLOUDS: [f64; 10] = [3.8, 5.0, 5.4, 5.7, 6.7, 4.5, 1.1, 1.5, 2.3, 2.3];

#[test]
fn the_recorded_cloud_pattern_never_enters_an_emergency() {
    // 10 s polls with +-1 A of noise and 10 % of polls dipping to -1.5 A (below the -1 A line),
    // for 6 hours of useful sun, over many seeds. A discharge run of 180 polls in a row would be
    // needed; at 10 % per poll that is impossible in practice, and the recorded samples never
    // fall below 1.1 A, so even the dips alone do not make a run.
    let mut starts = 0;
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut c = Controller::new(Config::default(), 0);
        let mut w = Plant { sys: false };
        let mut t = 0;
        while t < 6 * H {
            let base = CLOUDS[((t / 300) % 10) as usize];
            let dip = rng.unit() < 0.10;
            let amps = if dip {
                -1.5
            } else {
                base + (rng.unit() - 0.5) * 2.0
            };
            for h in c.tick(t, Some(reading(69.0, amps, true)), &mut w) {
                starts += usize::from(matches!(h, Hook::Start(_)));
                c.hook_result(&h, true, t);
            }
            t += 10;
        }
    }
    assert_eq!(starts, 0);
}

#[derive(Default, Debug)]
struct Snow {
    /// Lowest and last true state of charge (may go negative: the battery is empty).
    min_soc: f64,
    /// Lowest state of charge the BMS reported.
    min_bms: f64,
    /// Seconds from the start until the true charge first reached 30 % and 0 %.
    below_30: Option<u64>,
    empty: Option<u64>,
    entries: Vec<u64>,
    backstops: Vec<u64>,
    exits: Vec<u64>,
    /// Seconds with the site load on, per simulated day (24 h from the start).
    loads_on: Vec<u64>,
    final_soc: f64,
}

/// A battery on snow: no solar until `melt` (seconds from the start, `None` = never), `soc0` % at
/// 07:00 local (15:00 UTC) on 2026-12-19, for `days` days.
fn snow(soc0: f64, days: u64, melt: Option<u64>) -> Snow {
    let (lat, lon) = (41.83, -121.92);
    let start = 15 * H;
    let mut c = Controller::new(Config::default(), start);
    let mut w = Plant { sys: false };
    let mut soc = soc0;
    let mut bms = soc0;
    let mut st = Snow {
        min_soc: soc,
        min_bms: bms,
        loads_on: vec![0; days as usize],
        ..Snow::default()
    };
    let mut t = start;
    while t < start + days * 24 * H {
        let rel = t - start;
        let elev = sun::elevation_deg(DAY0 + t as f64, lat, lon).max(0.0);
        let solar = if melt.is_some_and(|m| rel >= m) {
            // Clear panels: up to 8 A at noon, scaled by the sun's height.
            8.0 * (elev / 25.0).min(1.0)
        } else {
            0.0
        };
        let load = if w.sys { EMERGENCY_AMPS } else { LOAD_AMPS };
        let amps = solar - load;
        let seen = if amps.abs() < DEADBAND_AMPS {
            0.0
        } else {
            amps
        };
        let step = 10.0 / (AH * 3600.0) * 100.0;
        soc = (soc + amps * step).min(100.0);
        bms = (bms + seen * step).min(100.0);
        st.min_soc = st.min_soc.min(soc);
        st.min_bms = st.min_bms.min(bms);
        if soc <= 30.0 {
            st.below_30.get_or_insert(rel);
        }
        if soc <= 0.0 {
            st.empty.get_or_insert(rel);
        }
        if !w.sys {
            st.loads_on[(rel / (24 * H)) as usize] += 10;
        }
        let up = sun::is_useful(DAY0 + t as f64, lat, lon);
        for h in c.tick(t, Some(reading(bms, seen, up)), &mut w) {
            match &h {
                Hook::Start(_) => {
                    w.sys = true;
                    st.entries.push(rel);
                }
                Hook::End(why) => {
                    w.sys = false;
                    if why == "max-duration" {
                        st.backstops.push(rel);
                    } else {
                        st.exits.push(rel);
                    }
                }
            }
            c.hook_result(&h, true, t);
        }
        t += 10;
    }
    st.final_soc = soc;
    st
}

#[test]
fn a_five_day_snow_event_cuts_after_half_an_hour_and_the_bms_never_sees_the_drain() {
    let st = snow(70.0, 5, None);
    eprintln!("{st:#?}");
    // First useful sun at Macdoel is 17:25 UTC = 2 h 25 into the run: entry about 30 min later.
    let first = st.entries[0];
    assert!(
        (2 * H + 25 * 60 + 1800..2 * H + 25 * 60 + 1900).contains(&first),
        "{first}"
    );
    // Held through the evening and the night: no end before the next morning's useful sun.
    assert!(st.exits.is_empty());
    assert!(
        st.backstops.iter().all(|b| b % (24 * H) >= 2 * H + 20 * 60),
        "{:?}",
        st.backstops
    );
    // One restore and one re-entry per day, each about the confirmation time apart.
    assert!(st.backstops.len() >= 3, "{:?}", st.backstops);
    for (b, e) in st.backstops.iter().zip(st.entries.iter().skip(1)) {
        let gap = e - b;
        assert!(
            (1800..1900).contains(&gap),
            "re-entry {gap} s after the restore"
        );
    }
    // The battery is not empty, but the BMS still reads far above the truth.
    assert!(st.min_soc > 5.0, "min {}", st.min_soc);
    assert!(st.min_bms > 60.0, "bms {}", st.min_bms);
    // Each day after the first the loads are on only for about the confirmation time.
    for (d, s) in st.loads_on.iter().enumerate().skip(1) {
        assert!(*s <= 1900, "day {d}: loads on {s} s");
    }
}

#[test]
fn snow_that_melts_ends_the_emergency_once_charging_and_stays_normal() {
    // Melt at noon on day 3 (about 5 h after the day-3 re-entry).
    let st = snow(70.0, 5, Some(2 * 24 * H + 5 * H));
    assert!(!st.exits.is_empty(), "no exit: {st:?}");
    let first_exit = st.exits[0];
    assert!(first_exit > 2 * 24 * H + 5 * H);
    // After the exit no re-entry at all: the panels carry the load.
    assert!(st.entries.iter().all(|e| *e < first_exit), "{st:?}");
    // The true charge recovers (it is lower than the BMS says after the uncounted emergency).
    assert!(st.final_soc > st.min_soc + 5.0, "{st:?}");
}

/// A melt late in a long snow event, when the true charge is nearly gone but the BMS still reads
/// about 60 %: the exit rule (charging) still restores the site, and clear days recharge it.
#[test]
fn a_late_melt_with_a_stale_bms_reading_recovers_on_clear_days() {
    for melt_day in [3, 4] {
        let st = snow(70.0, 10, Some(melt_day * 24 * H));
        eprintln!(
            "melt day {melt_day}: lowest true {:.1}%, BMS {:.1}%, end {:.1}%, empty {:?}",
            st.min_soc, st.min_bms, st.final_soc, st.empty
        );
        assert!(st.empty.is_none() && st.final_soc > st.min_soc, "{st:?}");
    }
}

/// Days of full overcast (no solar at all) a battery survives, by the state of charge at the start
/// of the first day. Run with `--nocapture` for the table.
#[test]
fn four_overcast_december_days_are_survived_from_the_usual_charge() {
    for (soc0, min_days) in [(90.0, 6.5), (70.0, 5.0), (50.0, 3.5), (35.0, 2.0)] {
        let st = snow(soc0, 12, None);
        let days = |t: Option<u64>| t.map(|t| t as f64 / (24 * H) as f64);
        eprintln!(
            "start {soc0}%: true charge 30% after {:?} days, empty after {:?} days, lowest BMS {:.0}%, {} restores",
            days(st.below_30),
            days(st.empty),
            st.min_bms,
            st.backstops.len()
        );
        assert!(days(st.empty).is_some_and(|d| d > min_days), "{soc0}");
    }
}
