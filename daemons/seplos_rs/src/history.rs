// SPDX-License-Identifier: AGPL-3.0-or-later
//! Battery history: a per-day summary kept for years, plus five-minute samples for the last 48 hours.
//! Stored as a small text file so it can be read and repaired with an editor. Samples are recorded
//! only while the clock is trusted, because a wrong date would put readings on the wrong day.

use std::collections::VecDeque;
use std::fmt::Write as _;

/// Seconds between stored recent samples.
pub const SAMPLE_SPACING_SECS: u64 = 300;
/// Recent samples kept: 48 hours.
pub const RECENT_KEEP: usize = 48 * 3600 / SAMPLE_SPACING_SECS as usize;
/// Days of daily summaries kept: about twenty years.
pub const DAYS_KEEP: usize = 366 * 20;
/// A gap longer than this between polls is not counted as time at the last current.
const MAX_GAP_SECS: u64 = 600;

// [@ANCHOR: seplos_rs_type_date]
/// A calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    /// Year, e.g. 2026.
    pub year: i32,
    /// Month 1-12.
    pub month: u8,
    /// Day of month 1-31.
    pub day: u8,
}

impl Date {
    // [@ANCHOR: seplos_rs_date_from_days]
    /// The date of a day count since 1970-01-01 (proleptic Gregorian).
    pub fn from_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Self { year, month, day }
    }

    // [@ANCHOR: seplos_rs_date_parse]
    fn parse(s: &str) -> Option<Self> {
        let mut p = s.split('-');
        let d = Self {
            year: p.next()?.parse().ok()?,
            month: p.next()?.parse().ok()?,
            day: p.next()?.parse().ok()?,
        };
        ((1..=12).contains(&d.month) && (1..=31).contains(&d.day)).then_some(d)
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

// [@ANCHOR: seplos_rs_type_day]
/// One day's summary.
#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    /// The (site-local) date.
    pub date: Date,
    /// Lowest state of charge seen, percent.
    pub min_soc: f32,
    /// Highest state of charge seen, percent.
    pub max_soc: f32,
    /// Amp-hours that went into the battery.
    pub ah_in: f32,
    /// Amp-hours that came out of the battery.
    pub ah_out: f32,
    /// Seconds spent in an emergency.
    pub emergency_secs: u32,
    /// Number of polls recorded.
    pub samples: u32,
}

// [@ANCHOR: seplos_rs_type_sample]
/// A stored recent sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// Unix time.
    pub unix: u64,
    /// State of charge, percent.
    pub soc: f32,
    /// Current in amps, positive when charging.
    pub current: f32,
    /// Pack voltage.
    pub voltage: f32,
    /// Lowest battery temperature, degrees C, when the BMS sent one.
    pub temp_min: Option<f32>,
    /// Highest battery temperature, degrees C.
    pub temp_max: Option<f32>,
    /// In an emergency at that time.
    pub emergency: bool,
}

// [@ANCHOR: seplos_rs_type_status]
/// The latest reading, shown at the top of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Status {
    /// Unix time of the reading.
    pub unix: u64,
    /// The reading.
    pub sample: Sample,
    /// Whether the clock was trusted.
    pub clock_trusted: bool,
}

/// Heater events kept (the oldest drop first).
pub const HEATER_KEEP: usize = 1000;

// [@ANCHOR: seplos_rs_struct_heater_event]
/// One Starlink dish heater event: a mode change (or its failure), a power sample, or a finished heating period.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaterEvent {
    /// Unix time.
    pub unix: u64,
    /// `set-auto`, `set-off`, `set-auto-failed`, `set-off-failed`, `status` or `period` (no commas).
    pub what: String,
    /// State of charge at that time, percent.
    pub soc: f32,
    /// Dish power in watts from `starlink-dish status`, when known.
    pub power_w: Option<f32>,
    /// For `period`: seconds the heater was allowed (`AUTO`).
    pub secs: Option<u64>,
}

// [@ANCHOR: seplos_rs_type_period]
/// A summary over several days, for the monthly and annual views.
#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    /// `YYYY-MM`, `YYYY`, or `MM` for the seasonal profile.
    pub label: String,
    /// Days that contributed.
    pub days: u32,
    /// Lowest state of charge on any contributing day.
    pub min_soc: f32,
    /// Mean of the daily minimum state of charge.
    pub avg_min_soc: f32,
    /// Mean amp-hours in per day.
    pub avg_ah_in: f32,
    /// Mean amp-hours out per day.
    pub avg_ah_out: f32,
    /// Total hours in emergency.
    pub emergency_hours: f32,
}

// [@ANCHOR: seplos_rs_type_history]
/// All stored history.
#[derive(Debug, Clone, Default)]
pub struct History {
    days: Vec<Day>,
    recent: VecDeque<Sample>,
    last_unix: Option<u64>,
    utc_offset_secs: i64,
    status: Option<Status>,
    hook_fault: Option<String>,
    heater: VecDeque<HeaterEvent>,
}

impl History {
    /// Empty history for a site whose local date is UTC plus `utc_offset_secs`.
    pub fn new(utc_offset_secs: i64) -> Self {
        Self {
            utc_offset_secs,
            ..Self::default()
        }
    }

    /// The latest reading, if any.
    pub fn status(&self) -> Option<Status> {
        self.status
    }

    /// Record the latest reading for display, trusted or not.
    pub fn set_status(&mut self, s: Status) {
        self.status = Some(s);
    }

    // [@ANCHOR: seplos_rs_history_hook_fault]
    /// The hook that keeps failing (for the page), or `None` when none does.
    pub fn hook_fault(&self) -> Option<&str> {
        self.hook_fault.as_deref()
    }

    /// Set or clear the failing-hook text shown on the page.
    pub fn set_hook_fault(&mut self, fault: Option<String>) {
        self.hook_fault = fault;
    }

    /// Daily summaries, oldest first.
    pub fn days(&self) -> &[Day] {
        &self.days
    }

    /// Recent samples, oldest first.
    pub fn recent(&self) -> impl Iterator<Item = &Sample> {
        self.recent.iter()
    }

    // [@ANCHOR: seplos_rs_history_record]
    /// Fold one reading taken at `s.unix` into the history.
    pub fn record(&mut self, s: Sample) {
        let dt = match self.last_unix {
            Some(l) if s.unix > l => (s.unix - l).min(MAX_GAP_SECS),
            _ => 0,
        };
        self.last_unix = Some(s.unix);
        let date = Date::from_days((s.unix as i64 + self.utc_offset_secs).div_euclid(86_400));
        let idx = match self.days.iter().position(|d| d.date == date) {
            Some(i) => i,
            None => {
                self.days.push(Day {
                    date,
                    min_soc: s.soc,
                    max_soc: s.soc,
                    ah_in: 0.0,
                    ah_out: 0.0,
                    emergency_secs: 0,
                    samples: 0,
                });
                self.days.sort_by_key(|d| d.date);
                if self.days.len() > DAYS_KEEP {
                    self.days.remove(0);
                }
                self.days.iter().position(|d| d.date == date).unwrap_or(0)
            }
        };
        if let Some(d) = self.days.get_mut(idx) {
            d.min_soc = d.min_soc.min(s.soc);
            d.max_soc = d.max_soc.max(s.soc);
            let hours = dt as f32 / 3600.0;
            d.ah_in += s.current.max(0.0) * hours;
            d.ah_out += (-s.current).max(0.0) * hours;
            if s.emergency {
                d.emergency_secs += dt as u32;
            }
            d.samples += 1;
        }
        let due = self
            .recent
            .back()
            .is_none_or(|l| s.unix >= l.unix + SAMPLE_SPACING_SECS);
        if due {
            self.recent.push_back(s);
            while self.recent.len() > RECENT_KEEP {
                self.recent.pop_front();
            }
        }
    }

    // [@ANCHOR: seplos_rs_history_heater]
    /// Add a dish heater event (kept in the history file as an `H` line).
    pub fn record_heater(&mut self, e: HeaterEvent) {
        self.heater.push_back(e);
        while self.heater.len() > HEATER_KEEP {
            self.heater.pop_front();
        }
    }

    /// The stored dish heater events, oldest first.
    pub fn heater_events(&self) -> impl Iterator<Item = &HeaterEvent> {
        self.heater.iter()
    }

    // [@ANCHOR: seplos_rs_history_periods]
    /// Summaries grouped by `key(date)`, in key order.
    pub fn periods(&self, key: impl Fn(&Date) -> String) -> Vec<Period> {
        let mut keys: Vec<String> = self.days.iter().map(|d| key(&d.date)).collect();
        keys.sort();
        keys.dedup();
        keys.into_iter()
            .map(|label| {
                let ds: Vec<&Day> = self.days.iter().filter(|d| key(&d.date) == label).collect();
                let n = ds.len().max(1) as f32;
                Period {
                    days: ds.len() as u32,
                    min_soc: ds.iter().map(|d| d.min_soc).fold(100.0, f32::min),
                    avg_min_soc: ds.iter().map(|d| d.min_soc).sum::<f32>() / n,
                    avg_ah_in: ds.iter().map(|d| d.ah_in).sum::<f32>() / n,
                    avg_ah_out: ds.iter().map(|d| d.ah_out).sum::<f32>() / n,
                    emergency_hours: ds.iter().map(|d| d.emergency_secs as f32).sum::<f32>()
                        / 3600.0,
                    label,
                }
            })
            .collect()
    }

    // [@ANCHOR: seplos_rs_history_to_text]
    /// Serialise for storage.
    pub fn to_text(&self) -> String {
        let mut s = String::from("# seplos_rs history v1\n");
        for d in &self.days {
            let _ = writeln!(
                s,
                "D,{},{:.1},{:.1},{:.3},{:.3},{},{}",
                d.date, d.min_soc, d.max_soc, d.ah_in, d.ah_out, d.emergency_secs, d.samples
            );
        }
        let dash = |v: Option<String>| v.unwrap_or_else(|| "-".into());
        for r in &self.recent {
            let _ = writeln!(
                s,
                "S,{},{:.1},{:.2},{:.2},{},{},{}",
                r.unix,
                r.soc,
                r.current,
                r.voltage,
                u8::from(r.emergency),
                dash(r.temp_min.map(|v| format!("{v:.1}"))),
                dash(r.temp_max.map(|v| format!("{v:.1}")))
            );
        }
        for e in &self.heater {
            let _ = writeln!(
                s,
                "H,{},{},{:.1},{},{}",
                e.unix,
                e.what,
                e.soc,
                dash(e.power_w.map(|w| format!("{w:.1}"))),
                dash(e.secs.map(|v| v.to_string()))
            );
        }
        s
    }

    // [@ANCHOR: seplos_rs_history_from_text]
    /// Parse stored text. Lines that do not parse are skipped, so a damaged file loses only those lines.
    pub fn from_text(text: &str, utc_offset_secs: i64) -> Self {
        let mut h = Self::new(utc_offset_secs);
        for line in text.lines() {
            let f: Vec<&str> = line.split(',').collect();
            match f.as_slice() {
                ["D", date, a, b, c, d, e, g] => {
                    if let (
                        Some(date),
                        Ok(min_soc),
                        Ok(max_soc),
                        Ok(ah_in),
                        Ok(ah_out),
                        Ok(emergency_secs),
                        Ok(samples),
                    ) = (
                        Date::parse(date),
                        a.parse(),
                        b.parse(),
                        c.parse(),
                        d.parse(),
                        e.parse(),
                        g.parse(),
                    ) {
                        h.days.push(Day {
                            date,
                            min_soc,
                            max_soc,
                            ah_in,
                            ah_out,
                            emergency_secs,
                            samples,
                        });
                    }
                }
                ["S", unix, soc, cur, volt, em, rest @ ..] if rest.len() <= 2 => {
                    if let (Ok(unix), Ok(soc), Ok(current), Ok(voltage)) =
                        (unix.parse(), soc.parse(), cur.parse(), volt.parse())
                    {
                        h.recent.push_back(Sample {
                            unix,
                            soc,
                            current,
                            voltage,
                            temp_min: rest.first().and_then(|v| v.parse().ok()),
                            temp_max: rest.get(1).and_then(|v| v.parse().ok()),
                            emergency: *em == "1",
                        });
                    }
                }
                ["H", unix, what, soc, power, secs] => {
                    if let (Ok(unix), Ok(soc)) = (unix.parse(), soc.parse()) {
                        h.heater.push_back(HeaterEvent {
                            unix,
                            what: (*what).to_string(),
                            soc,
                            power_w: power.parse().ok(),
                            secs: secs.parse().ok(),
                        });
                    }
                }
                _ => {}
            }
        }
        h.days.sort_by_key(|d| d.date);
        h.last_unix = h.recent.back().map(|s| s.unix);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(unix: u64, soc: f32, current: f32, emergency: bool) -> Sample {
        Sample {
            unix,
            soc,
            current,
            voltage: 52.0,
            temp_min: Some(-3.5),
            temp_max: None,
            emergency,
        }
    }

    // Tests [@ANCHOR: seplos_rs_history_heater]
    #[test]
    fn heater_events_round_trip_and_are_capped() {
        let mut h = History::new(0);
        let ev = |unix, what: &str, power_w, secs| HeaterEvent {
            unix,
            what: what.into(),
            soc: 61.5,
            power_w,
            secs,
        };
        h.record_heater(ev(100, "set-auto", Some(31.5), None));
        h.record_heater(ev(200, "period", None, Some(3600)));
        let back = History::from_text(&h.to_text(), 0);
        assert_eq!(
            back.heater_events().cloned().collect::<Vec<_>>(),
            h.heater_events().cloned().collect::<Vec<_>>()
        );
        for i in 0..HEATER_KEEP as u64 + 5 {
            h.record_heater(ev(i, "status", None, None));
        }
        assert_eq!(h.heater_events().count(), HEATER_KEEP);
    }

    // Tests [@ANCHOR: seplos_rs_history_to_text]
    // Tests [@ANCHOR: seplos_rs_history_from_text]
    #[test]
    fn sample_temperatures_round_trip_and_old_lines_still_load() {
        let mut h = History::new(0);
        h.record(s(100, 50.0, 1.0, false));
        let back = History::from_text(&h.to_text(), 0);
        let r = back.recent().next().copied();
        assert_eq!(
            r.map(|r| (r.temp_min, r.temp_max)),
            Some((Some(-3.5), None))
        );
        let old = History::from_text("S,100,50.0,1.00,52.00,0\n", 0);
        let r = old.recent().next().copied();
        assert_eq!(
            r.map(|r| (r.soc, r.temp_min, r.temp_max)),
            Some((50.0, None, None))
        );
    }

    // Tests [@ANCHOR: seplos_rs_date_from_days]
    #[test]
    fn dates_from_days_match_known_values() {
        assert_eq!(Date::from_days(0).to_string(), "1970-01-01");
        assert_eq!(Date::from_days(19_723).to_string(), "2024-01-01");
        assert_eq!(Date::from_days(19_782).to_string(), "2024-02-29");
        assert_eq!(Date::from_days(20_794).to_string(), "2026-12-07");
    }

    // Tests [@ANCHOR: seplos_rs_history_record]
    #[test]
    fn current_integrates_into_amp_hours_by_direction() {
        let mut h = History::new(0);
        let t = 1_793_491_200;
        h.record(s(t, 50.0, 10.0, false));
        h.record(s(t + 360, 51.0, 10.0, false)); // 6 minutes charging at 10 A = 1 Ah
        h.record(s(t + 720, 50.0, -20.0, true)); // then 6 minutes at -20 A taken as last reading: 2 Ah out
        let d = &h.days()[0];
        assert!((d.ah_in - 1.0).abs() < 0.01, "{d:?}");
        assert!((d.ah_out - 2.0).abs() < 0.01, "{d:?}");
        assert_eq!(d.emergency_secs, 360);
        assert_eq!((d.min_soc, d.max_soc), (50.0, 51.0));
    }

    #[test]
    fn long_gaps_are_not_counted() {
        let mut h = History::new(0);
        let t = 1_793_491_200;
        h.record(s(t, 50.0, 10.0, false));
        h.record(s(t + 36_000, 50.0, 10.0, false));
        assert!(h.days()[0].ah_in < 2.0);
    }

    #[test]
    fn local_date_follows_the_utc_offset() {
        // 2026-11-02 04:00 UTC is still 2026-11-01 in UTC-8.
        let mut h = History::new(-8 * 3600);
        h.record(s(1_793_491_200 + 86_400 + 4 * 3600, 50.0, 0.0, false));
        assert_eq!(h.days()[0].date.to_string(), "2026-11-01");
    }

    #[test]
    fn recent_samples_are_spaced_and_capped() {
        let mut h = History::new(0);
        let t = 1_793_491_200;
        for i in 0..20_000u64 {
            h.record(s(t + i * 60, 50.0, 0.0, false));
        }
        assert_eq!(h.recent().count(), RECENT_KEEP);
        let v: Vec<u64> = h.recent().map(|x| x.unix).collect();
        assert!(v.windows(2).all(|w| w[1] - w[0] >= SAMPLE_SPACING_SECS));
    }

    // Tests [@ANCHOR: seplos_rs_date_parse]
    // Tests [@ANCHOR: seplos_rs_history_to_text]
    // Tests [@ANCHOR: seplos_rs_history_from_text]
    #[test]
    fn text_round_trip_and_damage_tolerance() {
        let mut h = History::new(0);
        let t = 1_793_491_200;
        for i in 0..10u64 {
            h.record(s(t + i * 400, 40.0 + i as f32, 5.0, i > 5));
        }
        let text = h.to_text();
        let back = History::from_text(&format!("garbage\nD,bad\n{text}"), 0);
        assert_eq!(back.days().len(), h.days().len());
        assert_eq!(back.recent().count(), h.recent().count());
    }

    // Tests [@ANCHOR: seplos_rs_history_periods]
    #[test]
    fn months_and_years_group_days() {
        let text = "D,2025-12-30,20.0,80.0,40.0,50.0,3600,100\nD,2026-06-30,60.0,100.0,120.0,60.0,0,100\nD,2026-07-01,70.0,100.0,130.0,60.0,0,100\n";
        let h = History::from_text(text, 0);
        let m = h.periods(|d| format!("{:04}-{:02}", d.year, d.month));
        assert_eq!(m.len(), 3);
        let y = h.periods(|d| format!("{:04}", d.year));
        assert_eq!(y[1].days, 2);
        assert!((y[1].avg_ah_in - 125.0).abs() < 0.01);
        let season = h.periods(|d| format!("{:02}", d.month));
        let dec = season.iter().find(|p| p.label == "12").map(|p| p.avg_ah_in);
        assert_eq!(dec, Some(40.0));
        assert!((m[0].emergency_hours - 1.0).abs() < 0.01);
    }
}
