// SPDX-License-Identifier: AGPL-3.0-or-later
//! FT8: audio gathered into 15 s UTC slots, decoded, and appended to `<out>/ft8/<UTC day>.jsonl`, one line per
//! decode: `{"slot_utc", "band", "dial_hz", "audio_hz", "snr_db", "dt_s", "text"}`.

use crate::utc;
use ham_digital_modes::ft8::Ft8Decoder;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

/// FT8 slot length, seconds.
pub const SLOT_S: f64 = 15.0;
/// Least audio a slot needs to be decoded, seconds (a transmission is 12.64 s).
pub const MIN_SLOT_AUDIO_S: f64 = 12.8;

/// The audio of the slot being gathered on one channel.
// [@ANCHOR: vcr_ft8log_slot_buffer]
#[derive(Debug, Default)]
pub struct SlotBuffer {
    slot: i64,
    /// Seconds after the slot start at which the first sample arrived.
    offset_s: f64,
    samples: Vec<f32>,
}

/// A slot ready to decode.
// [@ANCHOR: vcr_ft8log_full_slot]
#[derive(Debug)]
pub struct FullSlot {
    /// Slot start, Unix seconds.
    pub start: f64,
    /// Seconds after the slot start of the first sample.
    pub offset_s: f64,
    /// Audio, full scale 1.0.
    pub samples: Vec<f32>,
}

impl SlotBuffer {
    /// Adds samples that arrived at `now`; when `now` is in a later slot, returns the previous one if it holds
    /// enough audio, and starts gathering the new one.
    // [@ANCHOR: vcr_ft8log_slot_buffer_push]
    pub fn push(&mut self, now: f64, samples: &[i16], rate: u32) -> Option<FullSlot> {
        let slot = (now / SLOT_S).floor() as i64;
        let mut done = None;
        if slot != self.slot {
            let old = std::mem::take(&mut self.samples);
            if old.len() as f64 >= MIN_SLOT_AUDIO_S * f64::from(rate) {
                done = Some(FullSlot {
                    start: self.slot as f64 * SLOT_S,
                    offset_s: self.offset_s,
                    samples: old,
                });
            }
            self.slot = slot;
            // The packet arrived at `now`; its first sample is one packet duration earlier.
            self.offset_s =
                (now - slot as f64 * SLOT_S - samples.len() as f64 / f64::from(rate.max(1)))
                    .max(0.0);
        }
        self.samples
            .extend(samples.iter().map(|s| f32::from(*s) / 32_768.0));
        done
    }
}

/// Decodes one slot: log lines for every message found (audio 100 to 3000 Hz).
// [@ANCHOR: vcr_ft8log_decode_slot]
pub fn decode_slot(slot: &FullSlot, rate: u32, band: &str, dial_hz: f64) -> Vec<Value> {
    let Some(mut d) = Ft8Decoder::new(rate, 100.0, 3000.0) else {
        return Vec::new();
    };
    d.feed(&slot.samples);
    d.decode_timed()
        .into_iter()
        .map(|(text, snr, audio_hz, t)| {
            json!({
                "slot_utc": utc::iso(slot.start),
                "band": band,
                "dial_hz": dial_hz,
                "audio_hz": audio_hz.round(),
                "snr_db": snr,
                "dt_s": ((f64::from(t) + slot.offset_s - 0.5) * 10.0).round() / 10.0,
                "text": text,
            })
        })
        .collect()
}

/// Appends lines to the day's log for a slot starting at `start`.
// [@ANCHOR: vcr_ft8log_append]
pub fn append(out_dir: &Path, start: f64, lines: &[Value]) -> std::io::Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let dir = out_dir.join("ft8");
    std::fs::create_dir_all(&dir)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{}.jsonl", utc::day(start))))?;
    let mut text = String::new();
    for l in lines {
        text.push_str(&l.to_string());
        text.push('\n');
    }
    f.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: vcr_ft8log_slot_buffer]
    // Tests [@ANCHOR: vcr_ft8log_full_slot]
    // Tests [@ANCHOR: vcr_ft8log_slot_buffer_push]
    // Tests [@ANCHOR: vcr_ft8log_decode_slot]
    // Tests [@ANCHOR: vcr_ft8log_append]
    use super::*;

    #[test]
    fn slots_are_gathered_handed_over_and_noise_decodes_to_nothing() {
        let mut b = SlotBuffer::default();
        let pkt = vec![0i16; 240];
        let t0 = 1_795_908_600.0; // a slot boundary
        assert!(b.push(t0 + 0.02, &pkt, 12_000).is_none());
        let mut t = t0 + 0.02;
        while t < t0 + 14.9 {
            t += 0.02;
            assert!(b.push(t, &pkt, 12_000).is_none());
        }
        let full = b.push(t0 + 15.01, &pkt, 12_000).unwrap();
        assert_eq!(full.start, t0);
        assert!(full.offset_s < 0.05, "{}", full.offset_s);
        assert!(full.samples.len() >= 12_000 * 14);
        assert!(decode_slot(&full, 12_000, "20m", 14_074_000.0).is_empty());
        // A slot with too little audio is dropped: only one packet in the slot starting at t0 + 15.
        assert!(b.push(t0 + 30.01, &pkt, 12_000).is_none());
        let dir = std::env::temp_dir().join(format!("vcr_ft8_{}", std::process::id()));
        append(&dir, t0, &[json!({"text": "CQ K6BP CM87"})]).unwrap();
        append(&dir, t0, &[]).unwrap();
        let text = std::fs::read_to_string(dir.join("ft8/2026-11-28.jsonl")).unwrap();
        assert_eq!(text, "{\"text\":\"CQ K6BP CM87\"}\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
