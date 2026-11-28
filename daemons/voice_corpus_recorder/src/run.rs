// SPDX-License-Identifier: AGPL-3.0-or-later
//! The two loops: control (spectrum passes, channel opening, refresh and removal, the disk guard) and audio (RTP
//! into segments and FT8 slots). They share the table of open channels.

use crate::config::{Config, Ft8Channel, Sideband, FT8_OFFSET};
use crate::detect::{find_voice, Active, Change, PeakHold, Tracker};
use crate::ft8log::{self, SlotBuffer};
use crate::segment::{Origin, Segment};
use crate::utc;
use radiod_client::command::{
    AudioChannel, Command, Encoding, Mode, Policy, SpectrumChannel, Ssrc,
};
use radiod_client::net::{Control, RtpSocket};
use radiod_client::rtp::RtpPacket;
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Channel lifetime asked of `radiod`, frames of 20 ms (refreshed every pass, so a dead recorder's channels go away).
pub const LIFETIME_FRAMES: u32 = 1500;
/// Spectrum bin width, Hz.
pub const BIN_HZ: f32 = 100.0;
/// Output sample rate assumed until `radiod` reports one.
pub const DEFAULT_RATE: u32 = 12_000;

/// What the audio loop needs to know about the open channels.
// [@ANCHOR: vcr_run_shared]
#[derive(Debug, Default)]
pub struct Shared {
    /// Open voice channels by SSRC.
    pub voice: HashMap<u32, Active>,
    /// FT8 channels by SSRC.
    pub ft8: HashMap<u32, Ft8Channel>,
    /// Output sample rate per SSRC, as `radiod` reported it.
    pub rate: HashMap<u32, u32>,
    /// False while the disk guard holds new voice segments back.
    pub recording: bool,
}

/// Locks the shared table, recovering a poisoned lock (a panicking loop must not stop the other).
// [@ANCHOR: vcr_run_lock]
fn lock(s: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Free space in GB of the file system holding `path` (`df`), `None` when it cannot be read.
// [@ANCHOR: vcr_run_free_gb]
pub fn free_gb(path: &Path) -> Option<f64> {
    let out = std::process::Command::new("df")
        .args(["--output=avail", "-B1"])
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let bytes: f64 = text.lines().nth(1)?.trim().parse().ok()?;
    Some(bytes / 1e9)
}

/// The audio channel command for a dial frequency.
// [@ANCHOR: vcr_run_audio_cmd]
fn audio_cmd(ssrc: u32, sideband: Sideband, dial_hz: f64) -> Result<Command, String> {
    Ok(Command::Audio(AudioChannel {
        ssrc: Ssrc::new(ssrc).map_err(|e| e.to_string())?,
        mode: match sideband {
            Sideband::Usb => Mode::Usb,
            Sideband::Lsb => Mode::Lsb,
        },
        frequency_hz: dial_hz,
        encoding: Encoding::Pcm16Be,
        lifetime_frames: LIFETIME_FRAMES,
        bandwidth_hz: None,
    }))
}

/// The control loop, until `stop` is set: opens the FT8 channels, then every `poll_interval_s` takes each band's
/// spectrum, opens and closes voice channels through the [`Tracker`], refreshes every channel, and once a minute
/// checks the disk. On the way out it removes all its channels.
// [@ANCHOR: vcr_run_control_loop]
pub async fn control_loop(
    cfg: Config,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let handle = tokio::runtime::Handle::current();
    let policy = Policy {
        max_lifetime_frames: LIFETIME_FRAMES,
        ..Policy::default()
    };
    let mut c = Control::open_on_port(
        &handle,
        cfg.status_group,
        cfg.status_port,
        Ipv4Addr::LOCALHOST,
        policy,
    )
    .map_err(|e| format!("cannot join {}:{}: {e}", cfg.status_group, cfg.status_port))?;
    let wait = Duration::from_secs(2);
    let mut ft8 = Vec::new();
    for (i, f) in cfg.ft8.iter().enumerate() {
        let ssrc = cfg.ssrc_base + FT8_OFFSET + i as u32;
        let cmd = audio_cmd(ssrc, Sideband::Usb, f.dial_hz)?;
        if let Ok(Some(st)) = c.request(&cmd, wait).await {
            let mut s = lock(&shared);
            s.rate.insert(
                ssrc,
                st.samprate
                    .and_then(|r| u32::try_from(r).ok())
                    .unwrap_or(DEFAULT_RATE),
            );
            s.ft8.insert(ssrc, f.clone());
        } else {
            eprintln!(
                "radiod did not acknowledge the FT8 channel at {} Hz; it is retried on refresh",
                f.dial_hz
            );
            lock(&shared).ft8.insert(ssrc, f.clone());
        }
        ft8.push((ssrc, cmd));
    }
    let mut tracker = Tracker::new(cfg.ssrc_base, cfg.max_voice_channels, cfg.hang_s);
    let mut holds: Vec<PeakHold> = cfg.bands.iter().map(|_| PeakHold::new(3)).collect();
    let mut last_disk = f64::MIN;
    lock(&shared).recording = true;
    while !stop.load(Ordering::Relaxed) {
        let now = utc::now();
        if now - last_disk >= 60.0 {
            last_disk = now;
            let free = free_gb(&cfg.out_dir);
            let ok = free.is_none_or(|g| g >= cfg.min_free_gb);
            let mut s = lock(&shared);
            if s.recording != ok {
                eprintln!(
                    "disk guard: {free:?} GB free in {}; voice recording {}",
                    cfg.out_dir.display(),
                    if ok { "resumed" } else { "paused" }
                );
            }
            s.recording = ok;
        }
        let recording = lock(&shared).recording;
        let mut changes = Vec::new();
        for (i, band) in cfg.bands.iter().enumerate() {
            let span = band.high_hz - band.low_hz + 4_000.0;
            let bins = ((span / f64::from(BIN_HZ)).ceil() as u32).clamp(64, 8_000);
            let center = (band.low_hz + band.high_hz) / 2.0;
            let cmd = Command::Spectrum(SpectrumChannel {
                ssrc: Ssrc::new(cfg.ssrc_base + i as u32).map_err(|e| e.to_string())?,
                center_hz: center,
                bin_count: bins,
                bin_hz: BIN_HZ,
                averaging: 10,
                lifetime_frames: LIFETIME_FRAMES,
                byte_format: false,
            });
            let Ok(Some(st)) = c.request(&cmd, wait).await else {
                continue;
            };
            let in_band: Vec<(f64, f32)> = st
                .spectrum_db(center)
                .into_iter()
                .filter(|(hz, _)| (band.low_hz - 3_000.0..=band.high_hz + 3_000.0).contains(hz))
                .collect();
            let held = holds[i].push(in_band);
            let (found, floor) = find_voice(&held, band, cfg.threshold_db);
            if recording {
                changes.extend(tracker.update(band, &found, floor.unwrap_or(f32::NAN), utc::now()));
            }
        }
        changes.extend(if recording {
            tracker.expire(utc::now())
        } else {
            tracker.close_all()
        });
        for ch in changes {
            match ch {
                Change::Open(a) => {
                    let cmd = audio_cmd(a.ssrc, a.sideband, a.dial_hz)?;
                    let rate = c
                        .request(&cmd, wait)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|st| st.samprate)
                        .and_then(|r| u32::try_from(r).ok())
                        .unwrap_or(DEFAULT_RATE);
                    let mut s = lock(&shared);
                    s.rate.insert(a.ssrc, rate);
                    s.voice.insert(a.ssrc, a);
                }
                Change::Close(ssrc) => {
                    {
                        let mut s = lock(&shared);
                        s.voice.remove(&ssrc);
                        s.rate.remove(&ssrc);
                    }
                    if let Ok(s) = Ssrc::new(ssrc) {
                        let _ = c.send(&Command::Remove(s)).await;
                    }
                }
            }
        }
        // Refresh: the full channel command is idempotent and re-creates a channel radiod lost (a bare poll would
        // re-create it with the template's defaults instead).
        for (_, cmd) in &ft8 {
            let _ = c.send(cmd).await;
        }
        let voice: Vec<Active> = lock(&shared).voice.values().cloned().collect();
        {
            let mut s = lock(&shared);
            for a in &tracker.active {
                s.voice.insert(a.ssrc, a.clone());
            }
        }
        for a in voice {
            let _ = c.send(&audio_cmd(a.ssrc, a.sideband, a.dial_hz)?).await;
        }
        tokio::time::sleep(Duration::from_secs_f64(cfg.poll_interval_s)).await;
    }
    let mut all: Vec<u32> = ft8.iter().map(|(s, _)| *s).collect();
    all.extend(tracker.close_all().into_iter().filter_map(|ch| match ch {
        Change::Close(s) => Some(s),
        Change::Open(_) => None,
    }));
    all.extend((0..cfg.bands.len() as u32).map(|i| cfg.ssrc_base + i));
    for s in all.into_iter().filter_map(|s| Ssrc::new(s).ok()) {
        let _ = c.send(&Command::Remove(s)).await;
    }
    Ok(())
}

/// The audio loop, until `stop` is set: 16-bit PCM RTP from the data group into one [`Segment`] per open voice
/// channel (closed when the channel goes, after 3 s without audio, or at `max_segment_s`) and into an FT8
/// [`SlotBuffer`] per FT8 channel (a full slot is decoded on its own thread). Finishes every segment on the way out.
// [@ANCHOR: vcr_run_audio_loop]
pub async fn audio_loop(
    cfg: Config,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let handle = tokio::runtime::Handle::current();
    let rtp = RtpSocket::open_on_port(&handle, cfg.data_group, cfg.data_port, Ipv4Addr::LOCALHOST)
        .map_err(|e| format!("cannot join {}:{}: {e}", cfg.data_group, cfg.data_port))?;
    let origin = Origin {
        site: cfg.site.clone(),
        receiver: cfg.receiver.clone(),
    };
    let mut segs: HashMap<u32, Segment> = HashMap::new();
    let mut slots: HashMap<u32, SlotBuffer> = HashMap::new();
    let mut buf = vec![0u8; 9000];
    let mut last_sweep = utc::now();
    let finish = |seg: Segment, ch: Option<&Active>| {
        if let Err(e) = seg.finish(&origin, ch, cfg.min_segment_s, cfg.flac) {
            eprintln!("cannot finish a segment: {e}");
        }
    };
    while !stop.load(Ordering::Relaxed) {
        let got = rtp
            .recv(&mut buf, Duration::from_millis(200))
            .await
            .map_err(|e| e.to_string())?;
        let now = utc::now();
        if let Some(n) = got {
            if let Ok(p) = RtpPacket::parse(&buf[..n]) {
                if p.payload.len() % 2 == 0 {
                    let samples: Vec<i16> = p
                        .payload
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i16::from_be_bytes(*b))
                        .collect();
                    let (voice, ft8, rate, recording) = {
                        let s = lock(&shared);
                        (
                            s.voice.get(&p.ssrc).cloned(),
                            s.ft8.get(&p.ssrc).cloned(),
                            s.rate.get(&p.ssrc).copied().unwrap_or(DEFAULT_RATE),
                            s.recording,
                        )
                    };
                    if let Some(a) = voice {
                        if segs
                            .get(&p.ssrc)
                            .is_some_and(|s| s.duration_s() >= cfg.max_segment_s)
                        {
                            if let Some(old) = segs.remove(&p.ssrc) {
                                finish(old, Some(&a));
                            }
                        }
                        if !segs.contains_key(&p.ssrc) && recording {
                            match Segment::open(&cfg.out_dir, &a, rate, now) {
                                Ok(s) => {
                                    segs.insert(p.ssrc, s);
                                }
                                Err(e) => eprintln!(
                                    "cannot open a segment in {}: {e}",
                                    cfg.out_dir.display()
                                ),
                            }
                        }
                        if let Some(s) = segs.get_mut(&p.ssrc) {
                            if let Err(e) = s.write(&samples, now) {
                                eprintln!("cannot write a segment: {e}");
                                if let Some(s) = segs.remove(&p.ssrc) {
                                    finish(s, Some(&a));
                                }
                            }
                        }
                    } else if let Some(f) = ft8 {
                        if let Some(full) =
                            slots.entry(p.ssrc).or_default().push(now, &samples, rate)
                        {
                            let out = cfg.out_dir.clone();
                            std::thread::spawn(move || {
                                let lines = ft8log::decode_slot(&full, rate, &f.band, f.dial_hz);
                                if let Err(e) = ft8log::append(&out, full.start, &lines) {
                                    eprintln!("cannot write the FT8 log: {e}");
                                }
                            });
                        }
                    }
                }
            }
        }
        if now - last_sweep >= 1.0 {
            last_sweep = now;
            let s = lock(&shared);
            let gone: Vec<u32> = segs
                .iter()
                .filter(|(k, seg)| !s.voice.contains_key(k) || now - seg.last_audio > 3.0)
                .map(|(k, _)| *k)
                .collect();
            let latest: Vec<Option<Active>> =
                gone.iter().map(|k| s.voice.get(k).cloned()).collect();
            drop(s);
            for (k, a) in gone.into_iter().zip(latest) {
                if let Some(seg) = segs.remove(&k) {
                    finish(seg, a.as_ref());
                }
            }
        }
    }
    let latest: HashMap<u32, Active> = lock(&shared).voice.clone();
    for (k, seg) in segs.drain() {
        finish(seg, latest.get(&k));
    }
    Ok(())
}

/// Runs both loops on one current-thread runtime until `stop` is set (or SIGTERM / SIGINT arrive), then cleans up.
// [@ANCHOR: vcr_run_run]
pub fn run(cfg: Config, stop: Arc<AtomicBool>) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.out_dir).map_err(|e| format!("{}: {e}", cfg.out_dir.display()))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start a runtime: {e}"))?;
    let shared = Arc::new(Mutex::new(Shared::default()));
    rt.block_on(async {
        let sig_stop = stop.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            if let (Ok(mut t), Ok(mut i)) = (
                signal(SignalKind::terminate()),
                signal(SignalKind::interrupt()),
            ) {
                tokio::select! { _ = t.recv() => {}, _ = i.recv() => {} }
                sig_stop.store(true, Ordering::Relaxed);
            }
        });
        let (a, b) = tokio::join!(
            control_loop(cfg.clone(), shared.clone(), stop.clone()),
            audio_loop(cfg.clone(), shared.clone(), stop.clone())
        );
        stop.store(true, Ordering::Relaxed);
        a.and(b)
    })
}
