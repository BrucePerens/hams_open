// SPDX-License-Identifier: AGPL-3.0-or-later
//! One voice segment: a 16-bit mono WAV written as the audio arrives, finished with a JSON sidecar and optionally
//! compressed to FLAC. Paths: `<out>/voice/<UTC day>/<band>/<UTC stamp>_<dial kHz>_<usb|lsb>.wav|flac` and `.json`.

use crate::detect::Active;
use crate::utc;
use serde_json::json;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The 44-byte header of a 16-bit PCM mono WAV holding `frames` samples.
// [@ANCHOR: vcr_segment_wav_header]
pub fn wav_header(rate: u32, frames: u32) -> [u8; 44] {
    let data = frames.saturating_mul(2);
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&data.saturating_add(36).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&1u16.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data.to_le_bytes());
    h
}

/// Who wrote a segment, for the sidecar.
// [@ANCHOR: vcr_segment_origin]
#[derive(Clone, Debug)]
pub struct Origin {
    /// Site name.
    pub site: String,
    /// Receiver description.
    pub receiver: String,
}

/// A segment being written.
// [@ANCHOR: vcr_segment_segment]
#[derive(Debug)]
pub struct Segment {
    wav: PathBuf,
    file: BufWriter<File>,
    frames: u64,
    rate: u32,
    start: f64,
    /// When the last audio arrived, Unix seconds.
    pub last_audio: f64,
    channel: Active,
}

impl Segment {
    /// Creates the WAV for `channel` starting at `now` (Unix seconds), with the directories it needs.
    // [@ANCHOR: vcr_segment_open]
    pub fn open(out_dir: &Path, channel: &Active, rate: u32, now: f64) -> std::io::Result<Segment> {
        let dir = out_dir
            .join("voice")
            .join(utc::day(now))
            .join(&channel.band);
        std::fs::create_dir_all(&dir)?;
        let khz = channel.dial_hz / 1000.0;
        let stem = format!("{}_{khz:.1}_{}", utc::stamp(now), channel.sideband.name());
        // A second signal on the same dial in the same second must not truncate the first one's file: take
        // `_2`, `_3`, ... when the name (as WAV, FLAC or sidecar) is already there.
        let mut n = 1;
        let (wav, mut file) = loop {
            let name = if n == 1 {
                stem.clone()
            } else {
                format!("{stem}_{n}")
            };
            let wav = dir.join(format!("{name}.wav"));
            if !wav.with_extension("flac").exists() && !wav.with_extension("json").exists() {
                match OpenOptions::new().write(true).create_new(true).open(&wav) {
                    Ok(f) => break (wav, BufWriter::new(f)),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            n += 1;
        };
        file.write_all(&wav_header(rate, 0))?;
        Ok(Segment {
            wav,
            file,
            frames: 0,
            rate,
            start: now,
            last_audio: now,
            channel: channel.clone(),
        })
    }

    /// Appends samples received at `now`.
    // [@ANCHOR: vcr_segment_write]
    pub fn write(&mut self, samples: &[i16], now: f64) -> std::io::Result<()> {
        let mut b = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            b.extend_from_slice(&s.to_le_bytes());
        }
        self.file.write_all(&b)?;
        self.frames += samples.len() as u64;
        self.last_audio = now;
        Ok(())
    }

    /// Seconds of audio written.
    // [@ANCHOR: vcr_segment_duration_s]
    pub fn duration_s(&self) -> f64 {
        self.frames as f64 / f64::from(self.rate.max(1))
    }

    /// Finishes the file: a segment shorter than `min_s` is deleted (`Ok(None)`); otherwise the header gets its sizes,
    /// the sidecar is written next to it, and with `flac` the WAV is compressed in a background thread (the sidecar
    /// is written first, naming the WAV, and rewritten to name the FLAC when that worked). Returns the sidecar path. `channel` is the channel's latest
    /// state (its level), when the caller has it.
    // [@ANCHOR: vcr_segment_finish]
    pub fn finish(
        mut self,
        origin: &Origin,
        channel: Option<&Active>,
        min_s: f64,
        flac: bool,
    ) -> std::io::Result<Option<PathBuf>> {
        self.file.flush()?;
        let dur = self.duration_s();
        if dur < min_s {
            drop(self.file);
            std::fs::remove_file(&self.wav)?;
            return Ok(None);
        }
        let frames = u32::try_from(self.frames).unwrap_or(u32::MAX);
        let mut f = self.file.into_inner().map_err(|e| e.into_error())?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wav_header(self.rate, frames))?;
        f.sync_all()?;
        drop(f);
        let ch = channel.unwrap_or(&self.channel);
        let mut side = json!({
            "format": "hams-voice-segment-1",
            "site": origin.site,
            "receiver": origin.receiver,
            "source_type": "onair_receiver",
            "band": ch.band,
            "mode": ch.sideband.name(),
            "dial_hz": ch.dial_hz,
            "start_utc": utc::iso(self.start),
            "end_utc": utc::iso(self.start + dur),
            "duration_s": (dur * 1000.0).round() / 1000.0,
            "sample_rate": self.rate,
            "channels": 1,
            "signal_level_db": ch.level_db,
            "band_floor_db": ch.floor_db,
            "ssrc": ch.ssrc,
            "recorder": concat!("voice_corpus_recorder ", env!("CARGO_PKG_VERSION")),
            "audio": file_name(&self.wav),
        });
        let json_path = self.wav.with_extension("json");
        // The sidecar is written before the background FLAC job starts and names the WAV; a recorder stopped while
        // `flac` runs (the thread dies with the process) then leaves a WAV with its sidecar, not a WAV with none.
        write_atomic(&json_path, &serde_json::to_vec_pretty(&side)?)?;
        if !flac {
            return Ok(Some(json_path));
        }
        let (wav, out) = (self.wav.clone(), json_path.clone());
        std::thread::spawn(move || {
            let fl = wav.with_extension("flac");
            let ok = std::process::Command::new("flac")
                .args(["--silent", "--force", "-o"])
                .arg(&fl)
                .arg(&wav)
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                side["audio"] = json!(file_name(&fl));
            }
            // The WAV goes only after the sidecar names the FLAC, so the file a sidecar names is always there.
            let renamed =
                serde_json::to_vec_pretty(&side).is_ok_and(|b| write_atomic(&out, &b).is_ok());
            if ok && renamed {
                let _ = std::fs::remove_file(&wav);
            }
        });
        Ok(Some(json_path))
    }
}

/// Replaces `path` by writing a temporary file beside it and renaming, so a reader never sees half a file.
// [@ANCHOR: vcr_segment_write_atomic]
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// The last component of a path, as text.
// [@ANCHOR: vcr_segment_file_name]
fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: vcr_segment_wav_header]
    // Tests [@ANCHOR: vcr_segment_origin]
    // Tests [@ANCHOR: vcr_segment_segment]
    // Tests [@ANCHOR: vcr_segment_open]
    // Tests [@ANCHOR: vcr_segment_write]
    // Tests [@ANCHOR: vcr_segment_duration_s]
    // Tests [@ANCHOR: vcr_segment_finish]
    // Tests [@ANCHOR: vcr_segment_file_name]
    // Tests [@ANCHOR: vcr_segment_write_atomic]
    use super::*;
    use crate::config::Sideband;

    fn chan() -> Active {
        Active {
            ssrc: 0xF100_1000,
            band: "20m".into(),
            sideband: Sideband::Usb,
            dial_hz: 14_250_000.0,
            opened: 0.0,
            last_seen: 0.0,
            level_db: -95.0,
            floor_db: -120.0,
        }
    }

    #[test]
    fn a_segment_is_a_valid_wav_with_a_sidecar_and_a_short_one_is_deleted() {
        let dir = crate::testdir::TestDir::new("seg");
        let origin = Origin {
            site: "test".into(),
            receiver: "fake".into(),
        };
        let t = 1_795_908_605.0;
        let mut s = Segment::open(&dir, &chan(), 12_000, t).unwrap();
        s.write(&vec![100i16; 36_000], t + 3.0).unwrap();
        assert!((s.duration_s() - 3.0).abs() < 1e-9);
        let side = s.finish(&origin, None, 2.0, false).unwrap().unwrap();
        assert_eq!(
            side,
            dir.join("voice/2026-11-28/20m/20261128T233005Z_14250.0_usb.json")
        );
        let wav = std::fs::read(side.with_extension("wav")).unwrap();
        assert_eq!(wav.len(), 44 + 72_000);
        assert_eq!(&wav[..44], &wav_header(12_000, 36_000));
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&side).unwrap()).unwrap();
        assert_eq!(v["audio"], "20261128T233005Z_14250.0_usb.wav");
        assert_eq!(
            (v["mode"].as_str(), v["duration_s"].as_f64()),
            (Some("usb"), Some(3.0))
        );
        assert_eq!(v["end_utc"], "2026-11-28T23:30:08.000Z");
        let mut short = Segment::open(&dir, &chan(), 12_000, t + 60.0).unwrap();
        short.write(&[1, 2, 3], t + 60.0).unwrap();
        let p = short.wav.clone();
        assert_eq!(short.finish(&origin, None, 2.0, false).unwrap(), None);
        assert!(!p.exists());
        assert_eq!(file_name(Path::new("/a/b.wav")), "b.wav");
    }
    #[test]
    fn two_segments_in_the_same_second_get_different_files() {
        let dir = crate::testdir::TestDir::new("seg_same");
        let t = 1_795_908_605.0;
        let mut a = Segment::open(&dir, &chan(), 12_000, t).unwrap();
        a.write(&[7i16; 100], t + 1.0).unwrap();
        let b = Segment::open(&dir, &chan(), 12_000, t).unwrap();
        assert_ne!(a.wav, b.wav);
        assert!(b.wav.to_string_lossy().ends_with("_usb_2.wav"));
        a.file.flush().unwrap();
        assert_eq!(std::fs::metadata(&a.wav).unwrap().len(), 44 + 200);
    }
    #[test]
    fn a_sidecar_rewrite_replaces_the_file_and_leaves_an_open_reader_the_whole_old_one() {
        use std::io::Read;
        let dir = crate::testdir::TestDir::new("seg_atomic");
        let path = dir.join("a.json");
        write_atomic(&path, b"the old, longer content").unwrap();
        let mut reader = std::fs::File::open(&path).unwrap();
        write_atomic(&path, b"new").unwrap();
        let mut seen = String::new();
        reader.read_to_string(&mut seen).unwrap();
        assert_eq!(seen, "the old, longer content");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(!dir.join("a.json.tmp").exists());
    }
    #[test]
    fn the_sidecar_exists_when_finish_returns_even_with_flac_on() {
        let dir = crate::testdir::TestDir::new("seg_flac");
        let origin = Origin {
            site: "test".into(),
            receiver: "fake".into(),
        };
        let t = 1_795_908_605.0;
        let mut s = Segment::open(&dir, &chan(), 12_000, t).unwrap();
        s.write(&vec![100i16; 36_000], t + 3.0).unwrap();
        let side = s.finish(&origin, None, 2.0, true).unwrap().unwrap();
        // Only existence: the background job may be rewriting the file (to name the FLAC) at this moment.
        assert!(side.exists(), "no sidecar when finish returned");
    }
}
