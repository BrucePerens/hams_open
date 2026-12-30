// SPDX-License-Identifier: AGPL-3.0-or-later
//! `seplos_rs`: poll a SEPLOS BMS and run a shell command when the battery enters or leaves an
//! emergency state.

use clap::Parser;
use seplos_rs::clock::{self, Evidence};
use seplos_rs::emergency::{Config, Controller, Hook, Reading, World};
use seplos_rs::heater::{Action, DishMode, Heater, HeaterConfig};
use seplos_rs::history::{HeaterEvent, History, Sample, Status};
use seplos_rs::telemetry::Telemetry;
use seplos_rs::{sun, telemetry};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// [@ANCHOR: seplos_rs_type_args]
/// Run a command when a SEPLOS battery enters or leaves an emergency state.
///
/// Emergency has two reasons and ends only when neither holds. Battery: the state of charge is below
/// 40%, or in useful daylight the battery has discharged by more than `--discharge-enter-amps`
/// at every poll for `--daylight-confirm-secs` (the panels do not carry the load, e.g. snow); it
/// ends charging (or full) at 50% for 10 minutes. With an untrusted clock only the charge counts:
/// below 40% in, 50% out. Starlink: no internet for 15 minutes; emergency mode powers the dish off, so every few
/// hours, while the battery charges in daylight, the emergency is left for a 15 minute test window
/// and re-entered at its end if the internet is still not there.
///
/// On entering an emergency the program `emergency_start` runs (turn off every load, including the
/// network, except the Pi and the solar system); on leaving it `emergency_end` runs (including the
/// network).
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
    /// Directory holding the hook programs `emergency_start` and `emergency_end`. They are run
    /// only from here, by full path, never looked up on PATH, so nothing else on the system can
    /// trigger them by name. Each must be an executable file that is not writable by group or
    /// others, in a directory that is not either.
    #[arg(long, default_value = "/usr/libexec/seplos_rs")]
    command_dir: String,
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
    /// host:port tried (TCP connect) to see whether the internet works; any one answering counts
    /// as up, so repeat it. Default: hams.com and three public resolvers, port 443.
    #[arg(long)]
    net_target: Vec<String>,
    /// Seconds between internet checks while the network is up.
    #[arg(long, default_value_t = 60)]
    net_check_interval: u64,
    /// Seconds without a successful check before Starlink counts as down (an emergency reason).
    #[arg(long, default_value_t = 15 * 60)]
    starlink_down_secs: u64,
    /// While the Starlink reason holds, seconds between test windows.
    #[arg(long, default_value_t = 3 * 3600)]
    starlink_test_interval: u64,
    /// Length of a Starlink test window in seconds (the dish needs time to warm up).
    #[arg(long, default_value_t = 15 * 60)]
    starlink_test_window: u64,
    /// Seconds between checks of the real system against the controller's state.
    #[arg(long, default_value_t = 3600)]
    reconcile_interval: u64,
    /// File naming the relay channels (`NETWORK_CHANNELS`). While it is unset or TBD the dish
    /// cannot be cut, so the Starlink reason is off.
    #[arg(long, default_value = "/etc/seplos_rs/loads.conf")]
    loads_conf: String,
    /// An emergency older than this many seconds ends when the battery is at 60% or more and the
    /// useful sun is up (the network is restored; the daylight test must confirm again for
    /// `--daylight-confirm-secs` before it re-enters). A flat battery is never ended by it.
    #[arg(long, default_value_t = 6 * 3600)]
    max_emergency_secs: u64,
    /// In useful daylight the net battery current must stay below minus `--discharge-enter-amps`
    /// for this many seconds without a break before the panels count as not carrying the load.
    #[arg(long, default_value_t = 1800)]
    daylight_confirm_secs: u64,
    /// Net discharge in amps (a positive number) that counts as the panels not carrying the load.
    #[arg(long, default_value_t = 1.0)]
    discharge_enter_amps: f32,
    /// Seconds a hook may run before it is killed.
    #[arg(long, default_value_t = 120)]
    hook_timeout: u64,
    /// The relay's status spool: a status report is written here every 5 minutes and at every emergency change, and the relay
    /// sends it to hams.com. Nothing is written while the directory does not exist.
    #[arg(long, default_value = "/var/lib/hams-local-relay/status-spool")]
    status_spool: String,
    /// The Waveshare relay tool, run for `status --json` to report channels 15 and 16 (skipped when absent).
    #[arg(long, default_value = "/usr/local/bin/waveshare-relay")]
    waveshare_relay: String,
    /// The dish tool, run as `status` for a one-line dish summary in the report (skipped when absent).
    #[arg(long, default_value = "/usr/local/bin/starlink-dish")]
    starlink_dish: String,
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
/// Run the hook `name` from `dir` with `env` added; true when it exited 0. A hook still running
/// after `timeout` is killed through its child handle (never by name), so one hung hook cannot
/// stall the polling.
fn run_hook(dir: &str, name: &str, env: &[(&str, String)], timeout: Duration) -> bool {
    run_hook_output(dir, name, &[], env, timeout, false).is_some()
}

// [@ANCHOR: seplos_rs_run_hook_output]
/// [`run_hook`] with arguments; `Some(stdout)` (empty unless `capture`) when it exited 0.
fn run_hook_output(
    dir: &str,
    name: &str,
    args: &[&str],
    env: &[(&str, String)],
    timeout: Duration,
    capture: bool,
) -> Option<String> {
    let dir = Path::new(dir);
    let path = dir.join(name);
    if let Err(e) = check_hook(dir, &path) {
        eprintln!("seplos_rs: not running {name}: {e}");
        return None;
    }
    eprintln!("seplos_rs: running {}", path.display());
    let mut cmd = Command::new(&path);
    cmd.args(args);
    if capture {
        cmd.stdout(std::process::Stdio::piped());
    }
    cmd.env("SEPLOS_EVENT", name);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("seplos_rs: could not run {name}: {e}");
            return None;
        }
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => {
                let mut out = String::new();
                if let Some(mut o) = child.stdout.take() {
                    let _ = std::io::Read::read_to_string(&mut o, &mut out);
                }
                return Some(out);
            }
            Ok(Some(s)) => {
                eprintln!("seplos_rs: {name} exited with {s}");
                return None;
            }
            Ok(None) if started.elapsed() >= timeout => {
                eprintln!(
                    "seplos_rs: {name} ran over {} s: killing it",
                    timeout.as_secs()
                );
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                eprintln!("seplos_rs: waiting for {name}: {e}");
                return None;
            }
        }
    }
}

// [@ANCHOR: seplos_rs_hook_fault_text]
/// The text the history page shows while `hook` keeps failing since unix time `since`.
fn hook_fault_text(hook: &Hook, since: u64, retry_secs: u64) -> String {
    let (name, why) = match hook {
        Hook::Start(r) => ("emergency_start", r),
        Hook::End(r) => ("emergency_end", r),
    };
    format!(
        "{name} ({why}) is failing since unix time {since}: the network relay board may be unreachable; retrying every {retry_secs} s"
    )
}

// [@ANCHOR: seplos_rs_observation_env]
fn observation_env(
    reason: &str,
    t: Option<&Telemetry>,
    r: Option<&Reading>,
) -> Vec<(&'static str, String)> {
    let flag = |b: bool| (if b { "1" } else { "0" }).to_string();
    let mut v = vec![("SEPLOS_REASON", reason.to_string())];
    if let Some(t) = t {
        v.push(("SEPLOS_SOC", format!("{:.1}", t.state_of_charge)));
        v.push(("SEPLOS_CURRENT", format!("{:.2}", t.current_amps)));
        v.push(("SEPLOS_VOLTAGE", format!("{:.2}", t.voltage)));
    }
    if let Some(r) = r {
        v.push(("SEPLOS_SUN_UP", flag(r.sun_up)));
        v.push(("SEPLOS_CHARGING", flag(r.charging)));
        v.push(("SEPLOS_CLOCK_TRUSTED", flag(r.clock_trusted)));
    }
    v
}

fn set_fault(history: &Mutex<History>, fault: Option<String>) {
    history
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .set_hook_fault(fault);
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
/// True when any `host:port` accepts a TCP connection within three seconds.
fn internet_reachable(targets: &[String]) -> bool {
    targets.iter().any(|t| {
        t.to_socket_addrs()
            .ok()
            .and_then(|mut a| a.next())
            .is_some_and(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok())
    })
}

// [@ANCHOR: seplos_rs_system_in_emergency]
/// Whether the emergency target is active (`systemctl is-active` exits 0 for active, 3 for
/// inactive); `None` when systemctl cannot be run or answers anything else.
fn system_in_emergency(target: &str) -> Option<bool> {
    match Command::new("systemctl")
        .args(["is-active", "--quiet", target])
        .status()
        .ok()?
        .code()?
    {
        0 => Some(true),
        3 => Some(false),
        _ => None,
    }
}

// [@ANCHOR: seplos_rs_network_configured]
/// Whether `NETWORK_CHANNELS` in the loads file names relay channels, that is the dish can be cut.
fn network_configured(path: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| {
        t.lines().any(|l| {
            let l = l.trim();
            l.strip_prefix("NETWORK_CHANNELS=").is_some_and(|v| {
                let v = v.trim().trim_matches(['"', '\'']).trim();
                !v.is_empty() && v != "TBD"
            })
        })
    })
}

// [@ANCHOR: seplos_rs_conf_value]
/// The value of `KEY=value` in the loads file (quotes stripped); `None` when absent or empty.
fn conf_value(path: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .filter_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
        .map(|v| v.trim().trim_matches(['"', '\'']).trim().to_string())
        .rfind(|v| !v.is_empty())
}

// [@ANCHOR: seplos_rs_heater_config]
/// The dish heater policy from the loads file: `DISH_HEATER_POLICY=on|off` (default off) and the
/// thresholds `DISH_HEATER_ON_SOC`, `DISH_HEATER_ON_CHARGING_SOC`, `DISH_HEATER_OFF_SOC`
/// (percent). Thresholds that are unreadable or not ordered `off < on_charging <= on` fall back to the defaults.
fn heater_config(path: &str) -> HeaterConfig {
    let mut c = HeaterConfig {
        enabled: conf_value(path, "DISH_HEATER_POLICY").is_some_and(|v| v == "on"),
        ..HeaterConfig::default()
    };
    let get = |key: &str, default: f32| {
        conf_value(path, key)
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(default)
    };
    let (on, on_charging, off) = (
        get("DISH_HEATER_ON_SOC", c.on_soc),
        get("DISH_HEATER_ON_CHARGING_SOC", c.on_charging_soc),
        get("DISH_HEATER_OFF_SOC", c.off_soc),
    );
    if off < on_charging && on_charging <= on && on <= 100.0 && off > 0.0 {
        (c.on_soc, c.on_charging_soc, c.off_soc) = (on, on_charging, off);
    } else {
        eprintln!("seplos_rs: DISH_HEATER_* thresholds must satisfy 0 < off < on_charging <= on <= 100; using the defaults");
    }
    c
}

// [@ANCHOR: seplos_rs_struct_heater_done]
/// What the dish worker reports back to the poll loop.
enum Done {
    Set(DishMode, bool),
    Status(Option<f32>),
}

// [@ANCHOR: seplos_rs_heater_worker]
/// Run the dish calls one at a time off the poll loop, through the `dish_heater` hook
/// (`dish_heater set auto|off`, `dish_heater power`), each bounded by `timeout`.
fn heater_worker(
    dir: &str,
    timeout: Duration,
    actions: &mpsc::Receiver<Action>,
    done: &mpsc::Sender<Done>,
) {
    for a in actions {
        let d = match a {
            Action::Set(m) => Done::Set(
                m,
                run_hook_output(dir, "dish_heater", &["set", m.name()], &[], timeout, false)
                    .is_some(),
            ),
            Action::Status => Done::Status(
                run_hook_output(dir, "dish_heater", &["power"], &[], timeout, true)
                    .and_then(|o| o.trim().parse().ok()),
            ),
        };
        if done.send(d).is_err() {
            return;
        }
    }
}

// [@ANCHOR: seplos_rs_type_real_world]
/// The real outside world for the controller.
struct RealWorld<'a> {
    targets: &'a [String],
    target: &'a str,
}

impl World for RealWorld<'_> {
    fn net_ok(&mut self) -> bool {
        internet_reachable(self.targets)
    }
    fn system_in_emergency(&mut self) -> Option<bool> {
        system_in_emergency(self.target)
    }
}

/// A cold pack takes no charge, so a site in an emergency can stay dark until the sun has warmed it.
const COLD_PACK_C: f32 = 5.0;

// [@ANCHOR: seplos_rs_cold_stall_note]
/// The one-line note for an emergency that cannot end because the pack is below 5 C and not charging; `None` otherwise.
/// Information only: nothing acts on it.
fn cold_stall_note(emergency: bool, t: Option<&Telemetry>, charging: bool) -> Option<String> {
    let cold = t?.temp_min.filter(|c| *c < COLD_PACK_C)?;
    (emergency && !charging).then(|| {
        format!(
            "emergency cannot end: pack at {cold:.1} C (below {COLD_PACK_C:.0} C) and not charging; waiting for it to warm"
        )
    })
}

// [@ANCHOR: seplos_rs_report_status]
/// Writes a status report into the relay's spool when one is due (every 5 minutes and at each emergency change). Never stops the
/// monitor: a spool that cannot be written is only logged.
fn report_status(
    args: &Args,
    schedule: &mut seplos_rs::status_report::Schedule,
    controller: &Controller,
    t: Option<&Telemetry>,
    trusted: bool,
    uptime_s: u64,
    last_error: &str,
) {
    use seplos_rs::status_report as sr;
    let emergency = controller.in_emergency();
    let reason = if emergency {
        controller.reason_text()
    } else {
        String::new()
    };
    let Some(event) = schedule.due(emergency, &reason) else {
        return;
    };
    let snapshot = sr::Snapshot {
        battery: t.map(|t| (t.state_of_charge, t.current_amps, t.voltage)),
        temps: t.and_then(|t| t.temp_min.zip(t.temp_max)),
        emergency,
        reason,
        clock_trusted: trusted,
        uptime_s,
        last_error: last_error.to_string(),
    };
    let extras = sr::extras(&args.waveshare_relay, &args.starlink_dish);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let report = sr::render(now / 1000, &snapshot, &extras, event.as_slice());
    if let Err(e) = sr::write_spool(Path::new(&args.status_spool), now, &report) {
        eprintln!(
            "seplos_rs: cannot write a status report to {}: {e}",
            args.status_spool
        );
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
    let cfg = Config {
        starlink_down_secs: args.starlink_down_secs,
        test_interval: args.starlink_test_interval,
        test_window: args.starlink_test_window,
        reconcile_interval: args.reconcile_interval,
        net_check_interval: args.net_check_interval,
        starlink_enabled: network_configured(&args.loads_conf),
        max_emergency_secs: args.max_emergency_secs,
        daylight_confirm_secs: args.daylight_confirm_secs,
        discharge_enter_amps: args.discharge_enter_amps,
        ..Config::default()
    };
    if !cfg.starlink_enabled {
        eprintln!(
            "seplos_rs: NETWORK_CHANNELS is not set in {}: the dish cannot be cut, so the Starlink reason is off",
            args.loads_conf
        );
    }
    let mut controller = Controller::at_start(cfg, 0);
    let targets: Vec<String> = if args.net_target.is_empty() {
        ["hams.com:443", "1.1.1.1:443", "8.8.8.8:443", "9.9.9.9:443"]
            .map(String::from)
            .to_vec()
    } else {
        args.net_target.clone()
    };
    let mut port = None;
    let mut last_trusted = load_last_trusted(&args.state_file);
    let mut last_ntp: Option<Instant> = None;
    let mut last_saved: Option<Instant> = None;
    let mut fault_since: Option<u64> = None;
    let notify_socket = std::env::var("NOTIFY_SOCKET").ok();
    let heater_cfg = heater_config(&args.loads_conf);
    let mut heater = Heater::new(heater_cfg, 0);
    let (action_tx, action_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    if heater_cfg.enabled {
        eprintln!("seplos_rs: dish heater policy on: {heater_cfg:?}");
        let (dir, timeout) = (
            args.command_dir.clone(),
            Duration::from_secs(args.hook_timeout),
        );
        std::thread::spawn(move || heater_worker(&dir, timeout, &action_rx, &done_tx));
    }
    let mut last_soc = 0.0;
    let mut cold_noted = false;
    let mut schedule = seplos_rs::status_report::Schedule::default();
    let mut last_error = String::new();
    loop {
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

        if port.is_none() {
            match open(&args) {
                Ok(p) => port = Some(p),
                Err(e) => eprintln!("seplos_rs: {}: {e}", args.device),
            }
        }
        // A failed read gives no reading: the controller keeps its last known state for a while
        // and then prefers normal mode. Reopen the port in case the adapter was unplugged.
        let mut telemetry_now = None;
        if let Some(p) = port.as_mut() {
            match telemetry::read(p, args.address, args.pack) {
                Ok(t) => {
                    telemetry_now = Some(t);
                    last_error.clear();
                }
                Err(e) => {
                    eprintln!("seplos_rs: read failed: {e}");
                    last_error = format!("read failed: {e}");
                    port = None;
                }
            }
        }
        let reading = telemetry_now.map(|t| Reading {
            soc: t.state_of_charge,
            charging: t.current_amps > args.charge_threshold,
            amps: t.current_amps,
            clock_trusted: trusted,
            sun_up: sun::reading_sun_up(trusted, now_f, args.latitude, args.longitude),
        });
        let mut world = RealWorld {
            targets: &targets,
            target: &args.emergency_target,
        };
        let hooks = controller.tick(started.elapsed().as_secs(), reading, &mut world);
        if let Some(t) = telemetry_now {
            let sample = Sample {
                unix: now,
                soc: t.state_of_charge,
                current: t.current_amps,
                voltage: t.voltage,
                temp_min: t.temp_min,
                temp_max: t.temp_max,
                emergency: controller.in_emergency(),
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
        let cold = cold_stall_note(
            controller.in_emergency(),
            telemetry_now.as_ref(),
            reading.is_some_and(|r| r.charging),
        );
        if let (Some(note), false) = (&cold, cold_noted) {
            eprintln!("seplos_rs: {note}");
        }
        cold_noted = cold.is_some();
        for hook in hooks {
            let (name, why) = match &hook {
                Hook::Start(r) => ("emergency_start", r),
                Hook::End(r) => ("emergency_end", r),
            };
            eprintln!("seplos_rs: {name}: reason {why}");
            if why == "max-duration" {
                eprintln!(
                    "seplos_rs: BACKSTOP: the emergency lasted over {} s with the battery at 60% or more; restoring the network",
                    args.max_emergency_secs
                );
            }
            let ok = run_hook(
                &args.command_dir,
                name,
                &observation_env(why, telemetry_now.as_ref(), reading.as_ref()),
                Duration::from_secs(args.hook_timeout),
            );
            controller.hook_result(&hook, ok, started.elapsed().as_secs());
            if !ok {
                eprintln!(
                    "seplos_rs: HOOK FAILED: {name}; trying again in {} s",
                    Config::default().hook_retry_secs
                );
            }
        }
        // The dish heater: report finished dish calls, then ask the policy what to do next. The
        // calls run on the worker thread, so a slow or dead dish never holds up this loop.
        let mono = started.elapsed().as_secs();
        if let Some(r) = reading {
            last_soc = r.soc;
        }
        let mut heater_events = Vec::new();
        while let Ok(d) = done_rx.try_recv() {
            match d {
                Done::Set(m, ok) => {
                    let ended = heater.set_done(m, ok, mono);
                    let what = format!("set-{}{}", m.name(), if ok { "" } else { "-failed" });
                    eprintln!("seplos_rs: dish heater {what} at {last_soc:.1}%");
                    heater_events.push((what, None, None));
                    if let Some(secs) = ended {
                        eprintln!("seplos_rs: dish heating period ended after {secs} s");
                        heater_events.push(("period".to_string(), None, Some(secs)));
                    }
                }
                Done::Status(power) => {
                    heater.status_done(mono);
                    eprintln!("seplos_rs: dish heater status: power {power:?} W at {last_soc:.1}%");
                    heater_events.push(("status".to_string(), power, None));
                }
            }
        }
        if !heater_events.is_empty() {
            let mut h = history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (what, power_w, secs) in heater_events {
                h.record_heater(HeaterEvent {
                    unix: now,
                    what,
                    soc: last_soc,
                    power_w,
                    secs,
                });
            }
        }
        // The dish is left alone in an emergency and while a hook is failing (the relays may not be in the state the controller thinks).
        let busy = controller.in_emergency() || controller.failing_hook().is_some();
        if let Some(a) = heater.tick(mono, reading, busy) {
            if action_tx.send(a).is_err() {
                eprintln!("seplos_rs: the dish heater worker has stopped");
            }
        }
        report_status(
            &args,
            &mut schedule,
            &controller,
            telemetry_now.as_ref(),
            trusted,
            started.elapsed().as_secs(),
            &last_error,
        );
        // Show a hook that keeps failing on the history page until it works.
        match controller.failing_hook() {
            Some(h) => {
                let since = *fault_since.get_or_insert(now);
                set_fault(
                    &history,
                    Some(hook_fault_text(h, since, Config::default().hook_retry_secs)),
                );
            }
            None => {
                fault_since = None;
                set_fault(&history, None);
            }
        }
        if last_history_save.is_none_or(|t| t.elapsed() >= Duration::from_secs(300)) {
            save_history(&history, &history_path);
            last_history_save = Some(Instant::now());
        }
        // A whole poll-and-decide cycle finished: tell the systemd watchdog. A hung cycle never
        // gets here, so systemd kills the daemon and ExecStopPost releases the relays.
        if let Err(e) = seplos_rs::notify::notify(notify_socket.as_deref(), "WATCHDOG=1") {
            eprintln!("seplos_rs: cannot notify systemd: {e}");
        }
        std::thread::sleep(Duration::from_secs(args.interval.max(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::fs::PermissionsExt;

    /// Tests that write a hook script and run it hold this for their whole length. While one test has
    /// the script open for writing, another test's fork would carry that descriptor into its child
    /// until the child execs, and the first test's exec fails with "Text file busy" (ETXTBSY).
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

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
        let _serial = serial();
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

    // Tests [@ANCHOR: seplos_rs_cold_stall_note]
    #[test]
    fn a_cold_uncharging_pack_in_an_emergency_gets_one_note() {
        let t = |c: Option<f32>| Telemetry {
            current_amps: 0.0,
            voltage: 52.0,
            state_of_charge: 35.0,
            temp_min: c,
            temp_max: c,
        };
        let note = cold_stall_note(true, Some(&t(Some(-3.0))), false);
        assert!(note.is_some_and(|n| n.contains("-3.0 C") && n.contains("not charging")));
        assert_eq!(cold_stall_note(true, Some(&t(Some(-3.0))), true), None);
        assert_eq!(cold_stall_note(false, Some(&t(Some(-3.0))), false), None);
        assert_eq!(cold_stall_note(true, Some(&t(Some(5.0))), false), None);
        assert_eq!(cold_stall_note(true, Some(&t(None)), false), None);
        assert_eq!(cold_stall_note(true, None, false), None);
    }

    fn observation() -> (Telemetry, Reading) {
        (
            Telemetry {
                current_amps: -3.0,
                voltage: 52.8,
                state_of_charge: 65.5,
                temp_min: Some(2.0),
                temp_max: Some(4.0),
            },
            Reading {
                soc: 65.5,
                sun_up: true,
                charging: false,
                amps: -3.0,
                clock_trusted: true,
            },
        )
    }

    // Tests [@ANCHOR: seplos_rs_observation_env]
    #[test]
    fn hook_environment() {
        let (t, r) = observation();
        let env = observation_env("why", Some(&t), Some(&r));
        let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("SEPLOS_REASON"), Some("why"));
        assert_eq!(get("SEPLOS_SOC"), Some("65.5"));
        assert_eq!(get("SEPLOS_CURRENT"), Some("-3.00"));
        assert_eq!(get("SEPLOS_SUN_UP"), Some("1"));
        assert_eq!(get("SEPLOS_CHARGING"), Some("0"));
        // No reading (the BMS did not answer): only the reason.
        assert_eq!(observation_env("x", None, None).len(), 1);
    }

    // Tests [@ANCHOR: seplos_rs_hook_fault_text]
    #[test]
    fn the_fault_text_names_the_hook_and_the_retry() {
        let t = hook_fault_text(&Hook::End("recovered".into()), 1_800_000_000, 60);
        assert!(t.contains("emergency_end (recovered)"), "{t}");
        assert!(t.contains("1800000000") && t.contains("every 60 s"), "{t}");
        assert!(hook_fault_text(&Hook::Start("battery".into()), 1, 60).contains("emergency_start"));
    }

    // Tests [@ANCHOR: seplos_rs_run_hook]
    #[test]
    fn hook_runs_with_environment() {
        let _serial = serial();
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
            &observation_env("r", Some(&observation().0), Some(&observation().1)),
            Duration::from_secs(5),
        );
        assert_eq!(
            std::fs::read_to_string(&out).ok().as_deref(),
            Some("emergency_start 65.5\n")
        );
        // A refused hook (not executable) does nothing and does not panic.
        script(&d, "emergency_end", "#!/bin/sh\ntouch x\n", 0o644);
        assert!(!run_hook(
            d.to_str().expect("utf8"),
            "emergency_end",
            &[],
            Duration::from_secs(5)
        ));
        assert!(!d.join("x").exists());
    }

    // Tests [@ANCHOR: seplos_rs_internet_reachable]
    // Tests [@ANCHOR: seplos_rs_system_in_emergency]
    #[test]
    fn reachability_and_target_checks_report_failure_cleanly() {
        assert!(!internet_reachable(&["127.0.0.1:9".to_string()]));
        assert!(!internet_reachable(&["not a target".to_string()]));
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        assert!(internet_reachable(&[
            "127.0.0.1:9".to_string(),
            l.local_addr().expect("addr").to_string()
        ]));
        assert!(!internet_reachable(&[]));
        assert_ne!(system_in_emergency("seplos-rs-no-such.target"), Some(true));
    }

    // Tests [@ANCHOR: seplos_rs_run_hook_output]
    #[test]
    fn hook_arguments_and_output_are_passed() {
        let _serial = serial();
        let t = scratch();
        let d = t.path().to_path_buf();
        let dir = d.to_str().expect("utf8");
        script(&d, "echo_args", "#!/bin/sh\necho \"$1-$2\"\n", 0o755);
        let run = |capture| {
            run_hook_output(
                dir,
                "echo_args",
                &["a", "b"],
                &[],
                Duration::from_secs(5),
                capture,
            )
        };
        assert_eq!(run(true).as_deref(), Some("a-b\n"));
        assert_eq!(run(false).as_deref(), Some(""));
        script(&d, "fails", "#!/bin/sh\necho x\nexit 1\n", 0o755);
        assert!(run_hook_output(dir, "fails", &[], &[], Duration::from_secs(5), true).is_none());
    }

    // Tests [@ANCHOR: seplos_rs_run_hook]
    #[test]
    fn hook_exit_status_and_timeout() {
        let _serial = serial();
        let t = scratch();
        let d = t.path().to_path_buf();
        let dir = d.to_str().expect("utf8");
        script(&d, "emergency_start", "#!/bin/sh\nexit 0\n", 0o755);
        script(&d, "emergency_end", "#!/bin/sh\nexit 3\n", 0o755);
        assert!(run_hook(
            dir,
            "emergency_start",
            &[],
            Duration::from_secs(5)
        ));
        assert!(!run_hook(dir, "emergency_end", &[], Duration::from_secs(5)));
        // A hung hook is killed at the timeout and reported as failed.
        script(&d, "probe_x", "#!/bin/sh\nexec sleep 30\n", 0o755);
        // (An unkilled hook would run its 30 s sleep to a successful exit, so `false` here proves the kill.)
        assert!(!run_hook(dir, "probe_x", &[], Duration::from_millis(300)));
    }

    // Tests [@ANCHOR: seplos_rs_network_configured]
    #[test]
    fn network_channels_must_be_set() {
        let t = scratch();
        let f = t.path().join("loads.conf");
        let fs = f.to_str().expect("utf8");
        assert!(!network_configured(fs), "missing file");
        for (text, want) in [
            ("NETWORK_CHANNELS=\"TBD\"\n", false),
            ("# NETWORK_CHANNELS=\"3\"\n", false),
            ("NETWORK_CHANNELS=\"\"\n", false),
            ("NETWORK_CHANNELS=\"3 4\"\n", true),
            ("X=1\nNETWORK_CHANNELS=7\n", true),
        ] {
            std::fs::write(&f, text).expect("write");
            assert_eq!(network_configured(fs), want, "{text}");
        }
    }

    // Tests [@ANCHOR: seplos_rs_conf_value]
    // Tests [@ANCHOR: seplos_rs_heater_config]
    #[test]
    fn heater_config_reads_the_loads_file() {
        let t = scratch();
        let f = t.path().join("loads.conf");
        let fs = f.to_str().expect("utf8");
        assert!(!heater_config(fs).enabled, "missing file: off");
        std::fs::write(&f, "# DISH_HEATER_POLICY=on\nDISH_HEATER_POLICY=\"off\"\n").expect("write");
        assert!(!heater_config(fs).enabled);
        std::fs::write(
            &f,
            "DISH_HEATER_POLICY=\"on\"\nDISH_HEATER_ON_SOC=\"70\"\nDISH_HEATER_ON_CHARGING_SOC=55\nDISH_HEATER_OFF_SOC=\"40\"\n",
        )
        .expect("write");
        let c = heater_config(fs);
        assert!(c.enabled);
        assert_eq!((c.on_soc, c.on_charging_soc, c.off_soc), (70.0, 55.0, 40.0));
        // Thresholds out of order fall back to the defaults (the policy stays on).
        std::fs::write(&f, "DISH_HEATER_POLICY=on\nDISH_HEATER_OFF_SOC=65\n").expect("write");
        let c = heater_config(fs);
        assert!(c.enabled);
        assert_eq!((c.on_soc, c.on_charging_soc, c.off_soc), (60.0, 50.0, 45.0));
        assert_eq!(conf_value(fs, "DISH_HEATER_OFF_SOC").as_deref(), Some("65"));
        assert_eq!(conf_value(fs, "NOPE"), None);
    }

    // Tests [@ANCHOR: seplos_rs_heater_worker]
    #[test]
    fn the_worker_runs_dish_calls_through_the_hook_and_reports() {
        let _serial = serial();
        let t = scratch();
        let d = t.path().to_path_buf();
        script(
            &d,
            "dish_heater",
            "#!/bin/sh\ncase \"$1 $2\" in \"set auto\") exit 0;; \"set off\") exit 1;; \"power \") echo 33.5;; esac\n",
            0o755,
        );
        let (atx, arx) = mpsc::channel();
        let (dtx, drx) = mpsc::channel();
        let dir = d.to_str().expect("utf8").to_string();
        let w = std::thread::spawn(move || heater_worker(&dir, Duration::from_secs(5), &arx, &dtx));
        atx.send(Action::Set(DishMode::Auto)).expect("send");
        atx.send(Action::Set(DishMode::Off)).expect("send");
        atx.send(Action::Status).expect("send");
        drop(atx);
        w.join().expect("worker");
        let got: Vec<_> = drx.try_iter().collect();
        assert!(matches!(got[0], Done::Set(DishMode::Auto, true)));
        assert!(matches!(got[1], Done::Set(DishMode::Off, false)));
        assert!(matches!(got[2], Done::Status(Some(p)) if (p - 33.5).abs() < 1e-3));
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
    // Tests [@ANCHOR: seplos_rs_report_status]
    #[test]
    fn a_report_is_written_to_the_spool_once_and_then_only_when_due() {
        let spool = scratch();
        let args = Args::parse_from([
            "seplos_rs",
            "--latitude",
            "41",
            "--longitude",
            "-122",
            "--status-spool",
            spool.path().to_str().expect("utf8"),
            "--waveshare-relay",
            "/nonexistent/board",
            "--starlink-dish",
            "/nonexistent/dish",
        ]);
        let controller = Controller::new(Config::default(), 0);
        let mut schedule = seplos_rs::status_report::Schedule::default();
        let t = Telemetry {
            current_amps: -3.0,
            voltage: 52.8,
            state_of_charge: 65.5,
            temp_min: Some(2.0),
            temp_max: Some(4.0),
        };
        report_status(&args, &mut schedule, &controller, Some(&t), true, 10, "");
        report_status(&args, &mut schedule, &controller, Some(&t), true, 15, "");
        let files: Vec<_> = std::fs::read_dir(spool.path())
            .expect("dir")
            .flatten()
            .collect();
        assert_eq!(files.len(), 1, "the second poll is not due");
        let text = std::fs::read_to_string(files[0].path()).expect("read");
        assert!(
            text.contains("\"soc\":65.5")
                && text.contains("\"temp_min\":2.0")
                && text.contains("\"emergency\":false"),
            "{text}"
        );
        assert!(!text.contains("dish"), "no dish tool, no key");
    }
}
