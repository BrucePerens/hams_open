// SPDX-License-Identifier: AGPL-3.0-or-later
//! `seplos_rs`: poll a SEPLOS BMS and run a shell command when the battery enters or leaves an
//! emergency state.

use clap::Parser;
use seplos_rs::clock::{self, Evidence};
use seplos_rs::emergency::{Monitor, Observation, Transition};
use seplos_rs::history::{History, Sample, Status};
use seplos_rs::link::Link;
use seplos_rs::probe::{Probe, ProbeAction};
use seplos_rs::{sun, telemetry};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Run a command when a SEPLOS battery enters or leaves an emergency state.
///
/// Emergency begins when the clock cannot be trusted, or the sun is up and the battery is not
/// charging, or the state of charge is 20% or less. It ends only when the clock is trusted, the sun
/// is up, the battery is charging, and the state of charge has reached 30%.
///
/// On entering an emergency the program `emergency_start` runs (turn off every load except the Pi and
/// the solar system); on leaving it `emergency_end` runs. While in an emergency, every
/// --probe-interval seconds `probe_start` runs and, --probe-duration seconds later, `probe_end` runs,
/// so a network that `emergency_start` switched off can come up long enough to sync the clock.
///
/// WARNING: the battery is a high-energy device and can be dangerous. This software has bugs and
/// limitations and must not be your only protection. See the README and LICENSE.
#[derive(Parser, Debug)]
#[command(version)]
struct Args {
    /// Serial device connected to the BMS RS-485 port.
    #[arg(short, long, default_value = "/dev/ttyUSB0")]
    device: String,
    /// Serial speed.
    #[arg(long, default_value_t = 19200)]
    baud: u32,
    /// BMS address (0-15).
    #[arg(long, default_value_t = 0)]
    address: u8,
    /// Battery pack number.
    #[arg(long, default_value_t = 1)]
    pack: u8,
    /// Site latitude in degrees, north positive. Used to decide whether the sun is up.
    #[arg(long, allow_negative_numbers = true)]
    latitude: f64,
    /// Site longitude in degrees, east positive.
    #[arg(long, allow_negative_numbers = true)]
    longitude: f64,
    /// Current in amps above which the battery counts as charging.
    #[arg(long, default_value_t = 0.5)]
    charge_threshold: f32,
    /// Seconds between polls of the battery.
    #[arg(long, default_value_t = 10)]
    interval: u64,
    /// Directory holding the hook programs `emergency_start`, `emergency_end`, `probe_start` and
    /// `probe_end`. They are run only from here, by full path, never looked up on PATH, so nothing
    /// else on the system can trigger them by name. Each must be an executable file that is not
    /// writable by group or others, in a directory that is not either.
    #[arg(long, default_value = "/usr/libexec/seplos_rs")]
    command_dir: String,
    /// Seconds between probe windows while in an emergency.
    #[arg(long, default_value_t = 6 * 3600)]
    probe_interval: u64,
    /// Seconds each probe window stays open. Allow time for a snow-covered dish to melt and connect.
    #[arg(long, default_value_t = 15 * 60)]
    probe_duration: u64,
    /// The installation has a working battery-backed RTC, so the clock survives a power loss.
    #[arg(long)]
    rtc_backed: bool,
    /// Days a past NTP sync is believed while the Pi stays powered.
    #[arg(long, default_value_t = 7)]
    max_free_run_days: u64,
    /// Address and port for the battery history web page. It has no login, so use a private address
    /// (the VPN or loopback), never a public one. Pass "off" to disable it.
    #[arg(long, default_value = "127.0.0.1:8080")]
    web_listen: String,
    /// Directory where battery history is kept.
    #[arg(long, default_value = "/var/lib/seplos_rs")]
    history_dir: String,
    /// File where the last time the clock was trusted is kept across restarts.
    #[arg(long, default_value = "/var/lib/seplos_rs/last_trusted")]
    state_file: String,
    /// File whose presence means "in an emergency", kept so a restarted monitor still ends it.
    #[arg(long, default_value = "/var/lib/seplos_rs/emergency")]
    emergency_file: String,
    /// URL checked to see whether the internet (Starlink) works; any one answering counts as up.
    /// Repeat the option to add a second target, so hams.com being down alone cannot cause an
    /// emergency.
    #[arg(long, default_value = "https://hams.com/")]
    net_url: Vec<String>,
    /// Seconds between internet checks while not in an emergency.
    #[arg(long, default_value_t = 60)]
    net_check_interval: u64,
    /// Seconds without a successful check before Starlink counts as down (an emergency reason).
    #[arg(long, default_value_t = 15 * 60)]
    starlink_down_secs: u64,
    /// While the Starlink reason holds, seconds between probe windows that recheck the internet
    /// (windows open only while the battery charges in daylight, or the clock is untrusted).
    #[arg(long, default_value_t = 3 * 3600)]
    starlink_recheck_secs: u64,
    /// Seconds between checks of the real system against the monitor's state.
    #[arg(long, default_value_t = 3600)]
    reconcile_interval: u64,
    /// The systemd target the emergency isolates; active means the system is in an emergency.
    #[arg(long, default_value = "hams-emergency.target")]
    emergency_target: String,
}

// [@ANCHOR: seplos_rs_check_hook]
/// Why a hook program may not be run.
fn check_hook(dir: &Path, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let dm = std::fs::metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !dm.is_dir() || dm.permissions().mode() & 0o022 != 0 {
        return Err(format!(
            "{} must be a directory not writable by group or others",
            dir.display()
        ));
    }
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mode = m.permissions().mode();
    if !m.is_file() || mode & 0o111 == 0 || mode & 0o022 != 0 {
        return Err(format!(
            "{} must be an executable file not writable by group or others",
            path.display()
        ));
    }
    Ok(())
}

// [@ANCHOR: seplos_rs_save_history]
/// Run the hook program `name` from `dir`, with `env` added to its environment.
fn save_history(history: &Mutex<History>, path: &Path) {
    let text = history
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .to_text();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)) {
        eprintln!("seplos_rs: cannot save history to {}: {e}", path.display());
    }
}

// [@ANCHOR: seplos_rs_run_hook]
fn run_hook(dir: &str, name: &str, env: &[(&str, String)]) {
    let dir = Path::new(dir);
    let path = dir.join(name);
    if let Err(e) = check_hook(dir, &path) {
        eprintln!("seplos_rs: not running {name}: {e}");
        return;
    }
    eprintln!("seplos_rs: running {}", path.display());
    let mut cmd = Command::new(&path);
    cmd.env("SEPLOS_EVENT", name);
    for (k, v) in env {
        cmd.env(k, v);
    }
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("seplos_rs: {name} exited with {s}"),
        Err(e) => eprintln!("seplos_rs: could not run {name}: {e}"),
    }
}

// [@ANCHOR: seplos_rs_observation_env]
fn observation_env(reason: &str, o: &Observation) -> Vec<(&'static str, String)> {
    let flag = |b: bool| (if b { "1" } else { "0" }).to_string();
    vec![
        ("SEPLOS_REASON", reason.to_string()),
        ("SEPLOS_SOC", format!("{:.1}", o.telemetry.state_of_charge)),
        ("SEPLOS_CURRENT", format!("{:.2}", o.telemetry.current_amps)),
        ("SEPLOS_VOLTAGE", format!("{:.2}", o.telemetry.voltage)),
        ("SEPLOS_SUN_UP", flag(o.sun_up)),
        ("SEPLOS_CHARGING", flag(o.charging)),
        ("SEPLOS_CLOCK_TRUSTED", flag(o.clock_trusted)),
    ]
}

fn open(args: &Args) -> Result<Box<dyn serialport::SerialPort>, serialport::Error> {
    serialport::new(&args.device, args.baud)
        .timeout(Duration::from_secs(3))
        .open()
}

fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn ntp_synchronized() -> bool {
    Command::new("timedatectl")
        .args(["show", "-p", "NTPSynchronized", "--value"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "yes")
}

fn load_last_trusted(path: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

// [@ANCHOR: seplos_rs_save_last_trusted]
fn save_last_trusted(path: &str, now: u64) {
    if let Some(dir) = Path::new(path).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(path, now.to_string()) {
        eprintln!("seplos_rs: cannot save {path}: {e}");
    }
}

// [@ANCHOR: seplos_rs_internet_reachable]
/// True when any of the URLs answers an HTTPS request within ten seconds.
fn internet_reachable(urls: &[String]) -> bool {
    urls.iter().any(|u| {
        Command::new("curl")
            .args(["-fsS", "-m", "10", "-o", "/dev/null", u])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

// [@ANCHOR: seplos_rs_system_in_emergency]
/// True when the emergency target is active, whatever the monitor remembers.
fn system_in_emergency(target: &str) -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", target])
        .status()
        .is_ok_and(|s| s.success())
}

// [@ANCHOR: seplos_rs_emergency_flag]
/// Record (file present) or clear (file absent) the emergency state across restarts.
fn set_emergency_flag(path: &str, on: bool) {
    let r = if on {
        if let Some(dir) = Path::new(path).parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(path, "1")
    } else {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    if let Err(e) = r {
        eprintln!("seplos_rs: cannot update {path}: {e}");
    }
}

// [@ANCHOR: seplos_rs_main]
fn main() {
    let args = Args::parse();
    if args.address > 15
        || !(-90.0..=90.0).contains(&args.latitude)
        || !(-180.0..=180.0).contains(&args.longitude)
    {
        eprintln!("seplos_rs: address must be 0-15, latitude -90..90, longitude -180..180");
        std::process::exit(2);
    }
    let started = Instant::now();
    // Site-local date for the history: UTC plus the longitude's whole-hour offset.
    let offset = (args.longitude / 15.0).round() as i64 * 3600;
    let history_path = Path::new(&args.history_dir).join("history.txt");
    let history = Arc::new(Mutex::new(
        std::fs::read_to_string(&history_path)
            .map_or_else(|_| History::new(offset), |t| History::from_text(&t, offset)),
    ));
    if args.web_listen != "off" {
        match TcpListener::bind(&args.web_listen) {
            Ok(listener) => {
                eprintln!("seplos_rs: history page on http://{}/", args.web_listen);
                let h = Arc::clone(&history);
                std::thread::spawn(move || seplos_rs::web::serve(&listener, &h));
            }
            Err(e) => eprintln!("seplos_rs: cannot listen on {}: {e}", args.web_listen),
        }
    }
    let mut last_history_save: Option<Instant> = None;
    let resumed = Path::new(&args.emergency_file).exists();
    if resumed {
        eprintln!(
            "seplos_rs: resuming the emergency from {}",
            args.emergency_file
        );
    }
    let mut monitor = Monitor::resumed(resumed);
    let mut probe = Probe::new(args.probe_interval, args.probe_duration);
    let mut port = None;
    let mut last_trusted = load_last_trusted(&args.state_file);
    let mut last_ntp: Option<Instant> = None;
    let mut last_saved: Option<Instant> = None;
    let mut link = Link::new(0, args.starlink_down_secs);
    let mut starlink_held = false;
    let mut last_net_check: Option<Instant> = None;
    let mut last_reconcile: Option<Instant> = None;
    let mut day_charging = false;
    loop {
        let mono = started.elapsed().as_secs();
        let now_f = now_unix_f64();
        let now = now_f as u64;
        let ntp = ntp_synchronized();
        if ntp {
            last_ntp = Some(Instant::now());
        }
        let trusted = clock::trusted(&Evidence {
            now_unix: now,
            ntp_synchronized: ntp,
            last_trusted_unix: last_trusted,
            secs_since_ntp_in_process: last_ntp.map(|t| t.elapsed().as_secs()),
            rtc_backed: args.rtc_backed,
            max_free_run_secs: args.max_free_run_days * 86_400,
        });
        // Remember the time only while it is believed, and no more than every ten minutes.
        if trusted && last_saved.is_none_or(|t| t.elapsed() >= Duration::from_secs(600)) {
            save_last_trusted(&args.state_file, now);
            last_trusted = Some(now);
            last_saved = Some(Instant::now());
        }

        // Check the internet while the network is up: normally, or inside a probe window of an
        // emergency. A success there clears the Starlink reason; an emergency's own end restarts
        // the countdown (the network was just powered back on).
        let in_em = monitor.in_emergency();
        if (!in_em || (probe.probing() && starlink_held))
            && last_net_check
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(args.net_check_interval.max(1)))
        {
            let ok = internet_reachable(&args.net_url);
            link.record(mono, ok);
            last_net_check = Some(Instant::now());
            if ok {
                starlink_held = false;
            }
        }
        if !in_em {
            starlink_held = link.down(mono);
        }

        if port.is_none() {
            match open(&args) {
                Ok(p) => port = Some(p),
                Err(e) => eprintln!("seplos_rs: {}: {e}", args.device),
            }
        }
        if let Some(p) = port.as_mut() {
            match telemetry::read(p, args.address, args.pack) {
                Ok(t) => {
                    let o = Observation {
                        telemetry: t,
                        clock_trusted: trusted,
                        sun_up: trusted && sun::is_up(now_f, args.latitude, args.longitude),
                        charging: t.current_amps > args.charge_threshold,
                        starlink_down: starlink_held,
                    };
                    day_charging = o.sun_up && o.charging;
                    let reconciled = if last_reconcile
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(args.reconcile_interval))
                    {
                        last_reconcile = Some(Instant::now());
                        let r = monitor.reconcile(&o, system_in_emergency(&args.emergency_target));
                        if monitor.in_emergency() {
                            set_emergency_flag(&args.emergency_file, true);
                        }
                        r
                    } else {
                        None
                    };
                    let transition = reconciled.or_else(|| monitor.update(&o));
                    {
                        let sample = Sample {
                            unix: now,
                            soc: t.state_of_charge,
                            current: t.current_amps,
                            voltage: t.voltage,
                            emergency: monitor.in_emergency(),
                        };
                        let mut h = history
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        h.set_status(Status {
                            unix: now,
                            sample,
                            clock_trusted: trusted,
                        });
                        if trusted {
                            h.record(sample);
                        }
                    }
                    match transition {
                        Some(Transition::Entered(reason)) => {
                            // Saved first, so a restart during or after the hook still ends it.
                            set_emergency_flag(&args.emergency_file, true);
                            run_hook(
                                &args.command_dir,
                                "emergency_start",
                                &observation_env(&reason.as_string(), &o),
                            );
                        }
                        Some(Transition::Exited) => {
                            run_hook(
                                &args.command_dir,
                                "emergency_end",
                                &observation_env("recovered", &o),
                            );
                            set_emergency_flag(&args.emergency_file, false);
                            link.reset(mono);
                            starlink_held = false;
                        }
                        None => {}
                    }
                }
                Err(e) => {
                    // A failed read changes nothing: the last known state stands. Reopen the port
                    // in case the adapter was unplugged.
                    eprintln!("seplos_rs: read failed: {e}");
                    port = None;
                }
            }
        }
        if last_history_save.is_none_or(|t| t.elapsed() >= Duration::from_secs(300)) {
            save_history(&history, &history_path);
            last_history_save = Some(Instant::now());
        }
        probe.set_interval(if starlink_held {
            args.starlink_recheck_secs
        } else {
            args.probe_interval
        });
        let may_open = !starlink_held || !trusted || day_charging;
        match probe.tick(
            started.elapsed().as_secs(),
            monitor.in_emergency(),
            may_open,
        ) {
            Some(ProbeAction::Start) => run_hook(&args.command_dir, "probe_start", &[]),
            Some(ProbeAction::End) => run_hook(&args.command_dir, "probe_end", &[]),
            None => {}
        }
        std::thread::sleep(Duration::from_secs(args.interval.max(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::fs::PermissionsExt;

    /// A fresh 0755 directory, removed when dropped.
    fn scratch() -> tempfile::TempDir {
        let t = tempfile::tempdir().expect("tempdir");
        std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(0o755)).expect("chmod");
        t
    }

    fn script(dir: &Path, name: &str, body: &str, mode: u32) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, body).expect("write");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).expect("chmod");
        p
    }

    // Tests [@ANCHOR: seplos_rs_check_hook]
    #[test]
    fn hook_permissions() {
        let t = scratch();
        let d = t.path().to_path_buf();
        let ok = script(&d, "ok", "#!/bin/sh\n", 0o755);
        assert!(check_hook(&d, &ok).is_ok());
        assert!(check_hook(&d, &script(&d, "w", "#!/bin/sh\n", 0o775)).is_err());
        assert!(check_hook(&d, &script(&d, "x", "#!/bin/sh\n", 0o644)).is_err());
        assert!(check_hook(&d, &d.join("missing")).is_err());
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o775)).expect("chmod");
        assert!(check_hook(&d, &ok).is_err());
    }

    fn observation() -> Observation {
        Observation {
            telemetry: seplos_rs::telemetry::Telemetry {
                current_amps: -3.0,
                voltage: 52.8,
                state_of_charge: 65.5,
            },
            sun_up: true,
            charging: false,
            clock_trusted: true,
            starlink_down: false,
        }
    }

    // Tests [@ANCHOR: seplos_rs_observation_env]
    #[test]
    fn hook_environment() {
        let env = observation_env("why", &observation());
        let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("SEPLOS_REASON"), Some("why"));
        assert_eq!(get("SEPLOS_SOC"), Some("65.5"));
        assert_eq!(get("SEPLOS_CURRENT"), Some("-3.00"));
        assert_eq!(get("SEPLOS_SUN_UP"), Some("1"));
        assert_eq!(get("SEPLOS_CHARGING"), Some("0"));
    }

    // Tests [@ANCHOR: seplos_rs_run_hook]
    #[test]
    fn hook_runs_with_environment() {
        let t = scratch();
        let d = t.path().to_path_buf();
        let out = d.join("out");
        script(
            &d,
            "emergency_start",
            &format!(
                "#!/bin/sh\necho \"$SEPLOS_EVENT $SEPLOS_SOC\" > {}\n",
                out.display()
            ),
            0o755,
        );
        run_hook(
            d.to_str().expect("utf8"),
            "emergency_start",
            &observation_env("r", &observation()),
        );
        assert_eq!(
            std::fs::read_to_string(&out).ok().as_deref(),
            Some("emergency_start 65.5\n")
        );
        // A refused hook (not executable) does nothing and does not panic.
        script(&d, "probe_start", "#!/bin/sh\ntouch x\n", 0o644);
        run_hook(d.to_str().expect("utf8"), "probe_start", &[]);
        assert!(!d.join("x").exists());
    }

    // Tests [@ANCHOR: seplos_rs_emergency_flag]
    #[test]
    fn emergency_flag_is_set_and_cleared() {
        let t = scratch();
        let p = t.path().join("sub").join("emergency");
        let ps = p.to_str().expect("utf8");
        set_emergency_flag(ps, false);
        assert!(!p.exists());
        set_emergency_flag(ps, true);
        assert!(p.exists());
        set_emergency_flag(ps, false);
        assert!(!p.exists());
    }

    // Tests [@ANCHOR: seplos_rs_internet_reachable]
    // Tests [@ANCHOR: seplos_rs_system_in_emergency]
    #[test]
    fn reachability_and_target_checks_report_failure_cleanly() {
        assert!(!internet_reachable(&["http://127.0.0.1:9/".to_string()]));
        assert!(!internet_reachable(&[]));
        assert!(!system_in_emergency("seplos-rs-no-such.target"));
    }

    // Tests [@ANCHOR: seplos_rs_save_history]
    // Tests [@ANCHOR: seplos_rs_save_last_trusted]
    #[test]
    fn history_and_state_files_are_saved() {
        let t = scratch();
        let d = t.path().to_path_buf();
        let h = Mutex::new(History::new(0));
        save_history(&h, &d.join("sub").join("history.txt"));
        assert!(d.join("sub").join("history.txt").exists());
        assert!(!d.join("sub").join("history.tmp").exists());
        let p = d.join("last").join("trusted");
        save_last_trusted(p.to_str().expect("utf8"), 1_800_000_000);
        assert_eq!(
            load_last_trusted(p.to_str().expect("utf8")),
            Some(1_800_000_000)
        );
    }
}
