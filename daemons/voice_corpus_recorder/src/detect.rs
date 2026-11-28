// SPDX-License-Identifier: AGPL-3.0-or-later
//! Finding SSB voice in a band's spectrum, and tracking the channels opened on it.
//!
//! A pass takes the band's spectrum (100 Hz bins), holds the peak of each bin over the last few passes (speech
//! comes and goes between syllables), and finds runs of bins above the noise floor that are as wide as an SSB voice
//! signal (1.2 to 3.6 kHz, gaps under 300 Hz bridged). The suppressed carrier is put 300 Hz below the run for USB and
//! 300 Hz above it for LSB, then snapped to the whole kilohertz when within 300 Hz (most operators sit on one) or to
//! 100 Hz otherwise. Narrow signals (CW, FT8, carriers) and wide ones (AM, broadband noise) are not voice candidates.

use crate::config::{Band, Sideband, VOICE_OFFSET};
use std::collections::VecDeque;

/// A voice signal found in one pass.
// [@ANCHOR: vcr_detect_candidate]
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Estimated dial (suppressed carrier) frequency, Hz.
    pub dial_hz: f64,
    /// Strongest bin, dB.
    pub level_db: f32,
    /// Lowest bin over the threshold, Hz.
    pub low_hz: f64,
    /// Highest bin over the threshold, Hz.
    pub high_hz: f64,
}

/// Narrowest run that counts as voice, Hz.
pub const MIN_WIDTH_HZ: f64 = 1200.0;
/// Widest run that counts as voice, Hz.
pub const MAX_WIDTH_HZ: f64 = 3600.0;
/// Largest gap bridged inside one run, Hz.
pub const GAP_HZ: f64 = 300.0;
/// Distance of the carrier from the voice's near edge, Hz.
pub const CARRIER_OFFSET_HZ: f64 = 300.0;
/// Two candidates closer than this are the same signal, Hz.
pub const SAME_SIGNAL_HZ: f64 = 1500.0;

/// The noise floor of a spectrum: the 30th percentile of its finite levels (`None` when there are none).
// [@ANCHOR: vcr_detect_floor_db]
pub fn floor_db(bins: &[(f64, f32)]) -> Option<f32> {
    let mut v: Vec<f32> = bins.iter().map(|b| b.1).filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() * 3 / 10])
}

/// Snaps an estimated carrier to the whole kilohertz when within 300 Hz of one, else to 100 Hz.
// [@ANCHOR: vcr_detect_snap_dial]
pub fn snap_dial(hz: f64) -> f64 {
    let k = (hz / 1000.0).round() * 1000.0;
    if (hz - k).abs() <= 300.0 {
        k
    } else {
        (hz / 100.0).round() * 100.0
    }
}

/// Voice candidates in `bins` (ascending frequency, dB), strongest first, with the floor used. Only candidates whose
/// carrier lies inside the band's edges are returned.
// [@ANCHOR: vcr_detect_find_voice]
pub fn find_voice(
    bins: &[(f64, f32)],
    band: &Band,
    threshold_db: f32,
) -> (Vec<Candidate>, Option<f32>) {
    let Some(floor) = floor_db(bins) else {
        return (Vec::new(), None);
    };
    let bin_hz = if bins.len() > 1 {
        bins[1].0 - bins[0].0
    } else {
        100.0
    };
    let over = floor + threshold_db;
    let mut runs: Vec<(f64, f64, f32)> = Vec::new();
    let mut cur: Option<(f64, f64, f32)> = None;
    for &(hz, db) in bins {
        if db.is_finite() && db > over {
            cur = Some(match cur {
                Some((lo, hi, pk)) if hz - hi <= GAP_HZ + bin_hz => (lo, hz, pk.max(db)),
                Some(done) => {
                    runs.push(done);
                    (hz, hz, db)
                }
                None => (hz, hz, db),
            });
        }
    }
    runs.extend(cur);
    let mut out: Vec<Candidate> = runs
        .into_iter()
        .filter(|(lo, hi, _)| (MIN_WIDTH_HZ..=MAX_WIDTH_HZ).contains(&(hi - lo + bin_hz)))
        .map(|(lo, hi, pk)| Candidate {
            dial_hz: snap_dial(match band.sideband {
                Sideband::Usb => lo - CARRIER_OFFSET_HZ,
                Sideband::Lsb => hi + CARRIER_OFFSET_HZ,
            }),
            level_db: pk,
            low_hz: lo,
            high_hz: hi,
        })
        .filter(|c| (band.low_hz..=band.high_hz).contains(&c.dial_hz))
        .collect();
    out.sort_by(|a, b| b.level_db.total_cmp(&a.level_db));
    (out, Some(floor))
}

/// The per-bin maximum over the last `depth` spectra of one band.
// [@ANCHOR: vcr_detect_peak_hold]
#[derive(Debug, Default)]
pub struct PeakHold {
    depth: usize,
    recent: VecDeque<Vec<(f64, f32)>>,
}

impl PeakHold {
    /// A hold over `depth` passes (at least one).
    // [@ANCHOR: vcr_detect_peak_hold_new]
    pub fn new(depth: usize) -> Self {
        PeakHold {
            depth: depth.max(1),
            recent: VecDeque::new(),
        }
    }

    /// Adds a spectrum and returns the held one. A spectrum of another shape (bin count or first frequency)
    /// starts the hold again.
    // [@ANCHOR: vcr_detect_peak_hold_push]
    pub fn push(&mut self, bins: Vec<(f64, f32)>) -> Vec<(f64, f32)> {
        let same = |a: &Vec<(f64, f32)>| {
            a.len() == bins.len() && a.first().map(|x| x.0) == bins.first().map(|x| x.0)
        };
        if !self.recent.iter().all(same) {
            self.recent.clear();
        }
        self.recent.push_back(bins);
        while self.recent.len() > self.depth {
            self.recent.pop_front();
        }
        let mut held = self.recent.back().cloned().unwrap_or_default();
        for s in &self.recent {
            for (h, x) in held.iter_mut().zip(s) {
                if x.1 > h.1 {
                    h.1 = x.1;
                }
            }
        }
        held
    }
}

/// A voice channel that is open.
// [@ANCHOR: vcr_detect_active]
#[derive(Clone, Debug, PartialEq)]
pub struct Active {
    /// Its SSRC.
    pub ssrc: u32,
    /// Band name.
    pub band: String,
    /// Sideband.
    pub sideband: Sideband,
    /// Dial frequency, Hz.
    pub dial_hz: f64,
    /// When it was opened, Unix seconds.
    pub opened: f64,
    /// When its signal was last seen, Unix seconds.
    pub last_seen: f64,
    /// Strongest level seen, dB.
    pub level_db: f32,
    /// The band's floor when it was last seen, dB.
    pub floor_db: f32,
}

/// What the tracker wants done in `radiod`.
// [@ANCHOR: vcr_detect_change]
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Open a voice channel.
    Open(Active),
    /// Remove the channel with this SSRC.
    Close(u32),
}

/// The open voice channels: which signal each follows and when each closes.
// [@ANCHOR: vcr_detect_tracker]
#[derive(Debug)]
pub struct Tracker {
    first: u32,
    next: u32,
    max: usize,
    hang_s: f64,
    /// The open channels.
    pub active: Vec<Active>,
}

impl Tracker {
    /// A tracker handing out SSRCs from `ssrc_base + VOICE_OFFSET` (wrapping within 0xF000 ids), at most `max`
    /// channels, each closing `hang_s` after its signal was last seen.
    // [@ANCHOR: vcr_detect_tracker_new]
    pub fn new(ssrc_base: u32, max: usize, hang_s: f64) -> Self {
        Tracker {
            first: ssrc_base + VOICE_OFFSET,
            next: 0,
            max,
            hang_s,
            active: Vec::new(),
        }
    }

    /// Takes one pass's candidates for `band`: a candidate near an open channel of the band keeps it open; a new
    /// one opens a channel while there is room (strongest first).
    // [@ANCHOR: vcr_detect_tracker_update]
    pub fn update(
        &mut self,
        band: &Band,
        found: &[Candidate],
        floor: f32,
        now: f64,
    ) -> Vec<Change> {
        let mut out = Vec::new();
        for c in found {
            if let Some(a) = self
                .active
                .iter_mut()
                .find(|a| a.band == band.name && (a.dial_hz - c.dial_hz).abs() < SAME_SIGNAL_HZ)
            {
                a.last_seen = now;
                a.level_db = a.level_db.max(c.level_db);
                a.floor_db = floor;
                continue;
            }
            if self.active.len() >= self.max {
                continue;
            }
            let a = Active {
                ssrc: self.first + self.next % 0xF000,
                band: band.name.clone(),
                sideband: band.sideband,
                dial_hz: c.dial_hz,
                opened: now,
                last_seen: now,
                level_db: c.level_db,
                floor_db: floor,
            };
            self.next = self.next.wrapping_add(1);
            self.active.push(a.clone());
            out.push(Change::Open(a));
        }
        out
    }

    /// Closes the channels whose signal has not been seen for `hang_s`.
    // [@ANCHOR: vcr_detect_tracker_expire]
    pub fn expire(&mut self, now: f64) -> Vec<Change> {
        let hang = self.hang_s;
        let (gone, keep): (Vec<Active>, Vec<Active>) = self
            .active
            .drain(..)
            .partition(|a| now - a.last_seen > hang);
        self.active = keep;
        gone.into_iter().map(|a| Change::Close(a.ssrc)).collect()
    }

    /// Closes every channel (recording paused or stopping).
    // [@ANCHOR: vcr_detect_tracker_close_all]
    pub fn close_all(&mut self) -> Vec<Change> {
        self.active
            .drain(..)
            .map(|a| Change::Close(a.ssrc))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: vcr_detect_candidate]
    // Tests [@ANCHOR: vcr_detect_floor_db]
    // Tests [@ANCHOR: vcr_detect_snap_dial]
    // Tests [@ANCHOR: vcr_detect_find_voice]
    // Tests [@ANCHOR: vcr_detect_peak_hold]
    // Tests [@ANCHOR: vcr_detect_peak_hold_new]
    // Tests [@ANCHOR: vcr_detect_peak_hold_push]
    // Tests [@ANCHOR: vcr_detect_active]
    // Tests [@ANCHOR: vcr_detect_change]
    // Tests [@ANCHOR: vcr_detect_tracker]
    // Tests [@ANCHOR: vcr_detect_tracker_new]
    // Tests [@ANCHOR: vcr_detect_tracker_update]
    // Tests [@ANCHOR: vcr_detect_tracker_expire]
    // Tests [@ANCHOR: vcr_detect_tracker_close_all]
    use super::*;

    fn band(sb: Sideband) -> Band {
        Band {
            name: "20m".into(),
            low_hz: 14_150_000.0,
            high_hz: 14_350_000.0,
            sideband: sb,
        }
    }

    /// A noise floor of -120 dB in 100 Hz bins across the band, with `(from, to, level)` humps.
    fn spectrum(humps: &[(f64, f64, f32)]) -> Vec<(f64, f32)> {
        (0..2000)
            .map(|i| {
                let hz = 14_150_000.0 + 100.0 * f64::from(i);
                let noise = -120.0 + ((i * 7919) % 5) as f32 * 0.5;
                let level = humps
                    .iter()
                    .filter(|(a, b, _)| (*a..=*b).contains(&hz))
                    .map(|h| h.2)
                    .fold(noise, f32::max);
                (hz, level)
            })
            .collect()
    }

    #[test]
    fn voice_is_found_narrow_and_wide_signals_are_not() {
        // USB voice 14.250.3 to 14.252.8 (dial 14.250), a gap inside it, an FT8-like 50 Hz signal, an AM-wide hump.
        let s = spectrum(&[
            (14_250_300.0, 14_251_200.0, -95.0),
            (14_251_400.0, 14_252_800.0, -100.0),
            (14_200_000.0, 14_200_100.0, -80.0),
            (14_300_000.0, 14_308_000.0, -90.0),
        ]);
        let (c, floor) = find_voice(&s, &band(Sideband::Usb), 10.0);
        assert!((floor.unwrap() + 119.5).abs() < 1.0, "{floor:?}");
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].dial_hz, 14_250_000.0);
        assert_eq!(c[0].level_db, -95.0);
        // The same hump read as LSB puts the carrier above it.
        let (l, _) = find_voice(&s, &band(Sideband::Lsb), 10.0);
        assert_eq!(l[0].dial_hz, 14_253_000.0);
        assert!(find_voice(&[], &band(Sideband::Usb), 10.0).0.is_empty());
        assert_eq!(floor_db(&[]), None);
        assert_eq!(snap_dial(14_250_240.0), 14_250_000.0);
        assert_eq!(snap_dial(14_250_460.0), 14_250_500.0);
        assert_eq!(snap_dial(7_188_340.0), 7_188_300.0);
    }

    #[test]
    fn peak_hold_keeps_the_maximum_and_restarts_on_a_new_shape() {
        let mut h = PeakHold::new(2);
        assert_eq!(
            h.push(vec![(1.0, -10.0), (2.0, -5.0)]),
            vec![(1.0, -10.0), (2.0, -5.0)]
        );
        assert_eq!(
            h.push(vec![(1.0, -3.0), (2.0, -9.0)]),
            vec![(1.0, -3.0), (2.0, -5.0)]
        );
        // The first spectrum has left the hold.
        assert_eq!(
            h.push(vec![(1.0, -20.0), (2.0, -20.0)]),
            vec![(1.0, -3.0), (2.0, -9.0)]
        );
        assert_eq!(h.push(vec![(5.0, -1.0)]), vec![(5.0, -1.0)]);
    }

    #[test]
    fn tracker_opens_keeps_caps_and_expires() {
        let b = band(Sideband::Usb);
        let mut t = Tracker::new(0xF100_0000, 2, 20.0);
        let cand = |hz: f64, db: f32| Candidate {
            dial_hz: hz,
            level_db: db,
            low_hz: hz + 300.0,
            high_hz: hz + 2800.0,
        };
        let ch = t.update(
            &b,
            &[
                cand(14_250_000.0, -90.0),
                cand(14_200_000.0, -95.0),
                cand(14_300_000.0, -99.0),
            ],
            -120.0,
            100.0,
        );
        assert_eq!(ch.len(), 2, "capped at two");
        let Change::Open(a) = &ch[0] else { panic!() };
        assert_eq!((a.ssrc, a.dial_hz), (0xF100_1000, 14_250_000.0));
        // 14.2505 is the same signal as 14.250: no new channel, seen again.
        assert!(t
            .update(&b, &[cand(14_250_500.0, -85.0)], -120.0, 110.0)
            .is_empty());
        assert_eq!(t.active[0].level_db, -85.0);
        // At 125 s the 14.200 channel (seen at 100) has expired, the 14.250 one (seen at 110) has not.
        assert_eq!(t.expire(125.0), vec![Change::Close(0xF100_1001)]);
        assert_eq!(t.close_all(), vec![Change::Close(0xF100_1000)]);
        assert!(t.active.is_empty());
    }
}
