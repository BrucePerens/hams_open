// SPDX-License-Identifier: AGPL-3.0-or-later
//! Physical scenarios for the daylight test: the real cloud pattern of 2026-12-19 must never cut
//! the site, and a multi-day snow cover on the panels must keep the battery healthy.
//!
//! The battery is modelled from the net current: 100 Ah at 52 V (5.2 kWh; an assumption, the
//! README gives no capacity), a 90 W site load (1.73 A) that is off in an emergency, leaving the
//! Pi alone at 8 W (0.15 A). The sun is the real sun at Macdoel (41.83 N, 121.92 W) in December.

use seplos_rs::emergency::{Config, Controller, Hook, Reading, World};
use seplos_rs::sun;

const H: u64 = 3600;
const VOLTS: f64 = 52.0;
const AH: f64 = 100.0;
const LOAD_AMPS: f64 = 90.0 / VOLTS;
const PI_AMPS: f64 = 8.0 / VOLTS;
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
    min_soc: f64,
    entries: Vec<u64>,
    backstops: Vec<u64>,
    exits: Vec<u64>,
    /// Seconds with the site load on, per simulated day (24 h from the start).
    loads_on: Vec<u64>,
    final_soc: f64,
}

/// A battery on snow: no solar until `melt` (seconds from the start, `None` = never), 70 % at
/// 07:00 local (15:00 UTC) on 2026-12-19, for `days` days.
fn snow(days: u64, melt: Option<u64>) -> Snow {
    let (lat, lon) = (41.83, -121.92);
    let start = 15 * H;
    let mut c = Controller::new(Config::default(), start);
    let mut w = Plant { sys: false };
    let mut soc = 70.0_f64;
    let mut st = Snow {
        min_soc: soc,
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
        let load = if w.sys { PI_AMPS } else { LOAD_AMPS };
        let amps = solar - load;
        soc = (soc + amps * 10.0 / (AH * 3600.0) * 100.0).min(100.0);
        st.min_soc = st.min_soc.min(soc);
        if !w.sys {
            st.loads_on[(rel / (24 * H)) as usize] += 10;
        }
        let up = sun::is_useful(DAY0 + t as f64, lat, lon);
        for h in c.tick(t, Some(reading(soc, amps, up)), &mut w) {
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
fn a_five_day_snow_event_cuts_after_half_an_hour_and_never_drains_below_30_percent() {
    let st = snow(5, None);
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
    // The battery stays healthy.
    assert!(st.min_soc > 40.0, "min {}", st.min_soc);
    // Each day after the first the loads are on only for about the confirmation time.
    for (d, s) in st.loads_on.iter().enumerate().skip(1) {
        assert!(*s <= 1900, "day {d}: loads on {s} s");
    }
}

#[test]
fn snow_that_melts_ends_the_emergency_once_charging_and_stays_normal() {
    // Melt at noon on day 3 (about 5 h after the day-3 re-entry).
    let st = snow(5, Some(2 * 24 * H + 5 * H));
    assert!(!st.exits.is_empty(), "no exit: {st:?}");
    let first_exit = st.exits[0];
    assert!(first_exit > 2 * 24 * H + 5 * H);
    // After the exit no re-entry at all: the panels carry the load.
    assert!(st.entries.iter().all(|e| *e < first_exit), "{st:?}");
    assert!(st.final_soc > 50.0);
}
