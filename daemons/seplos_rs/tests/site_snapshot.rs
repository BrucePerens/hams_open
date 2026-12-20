// SPDX-License-Identifier: AGPL-3.0-or-later
//! `site_snapshot` against an in-process fake Reolink camera (needs the `curl` program).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seplos_rs::snapshot::{self, Config};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct Opts {
    login_ok: bool,
    snap_delay: Duration,
    snap_ok: bool,
}

struct Fake {
    addr: String,
    log: Arc<Mutex<Vec<String>>>,
    ir: Arc<Mutex<String>>,
}

impl Fake {
    fn count(&self, needle: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains(needle))
            .count()
    }
    fn commands(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

fn jpeg() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(2000, 1000, image::Rgb([90, 120, 200]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

fn serve(o: Opts) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let log = Arc::new(Mutex::new(vec![]));
    let ir = Arc::new(Mutex::new("Off".to_string()));
    let (log2, ir2) = (log.clone(), ir.clone());
    let pic = jpeg();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (log, ir, o, pic) = (log2.clone(), ir2.clone(), o.clone(), pic.clone());
            std::thread::spawn(move || {
                let mut buf = vec![];
                let mut b = [0u8; 4096];
                let (head_end, len) = loop {
                    let n = s.read(&mut b).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&b[..n]);
                    let t = String::from_utf8_lossy(&buf).to_string();
                    if let Some(i) = t.find("\r\n\r\n") {
                        let len = t[..i]
                            .to_lowercase()
                            .split("content-length:")
                            .nth(1)
                            .and_then(|r| r.split("\r\n").next()?.trim().parse().ok())
                            .unwrap_or(0usize);
                        break (i + 4, len);
                    }
                };
                while buf.len() < head_end + len {
                    let n = s.read(&mut b).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&b[..n]);
                }
                let t = String::from_utf8_lossy(&buf).to_string();
                let line = t.lines().next().unwrap_or("");
                let cmd = line
                    .split("cmd=")
                    .nth(1)
                    .unwrap_or("")
                    .split(['&', ' '])
                    .next()
                    .unwrap_or("");
                let path = line.split(' ').nth(1).unwrap_or("");
                let want = if cmd == "Snap" {
                    "/cgi-bin/api.cgi?"
                } else {
                    "/api.cgi?"
                };
                if !path.starts_with(want) {
                    let _ = s.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                }
                let body = t[head_end.min(t.len())..].to_string();
                log.lock().unwrap().push(format!("{cmd} {body}"));
                let json = |v: &str| {
                    format!("[{{\"cmd\":\"{cmd}\",\"code\":0,\"value\":{v}}}]").into_bytes()
                };
                let out: Vec<u8> = match cmd {
                    "Login" if o.login_ok => json("{\"Token\":{\"leaseTime\":3600,\"name\":\"tok123\"}}"),
                    "Login" => b"[{\"cmd\":\"Login\",\"code\":1,\"error\":{\"detail\":\"login failed\",\"rspCode\":-7}}]".to_vec(),
                    "GetPtzPreset" => json("{\"PtzPreset\" : {\n \"channel\" : 0,\n \"table\" : [\n {\"enable\":1,\"id\":1,\"name\":\"rodent trap\"},\n {\"enable\":1,\"id\":2,\"name\":\"Mount Shasta\"},\n {\"enable\":1,\"id\":3,\"name\":\"Solar panels\"},\n {\"enable\":1,\"id\":4,\"name\":\"Starlink antenna\"},\n {\"enable\":1,\"id\":5,\"name\":\"Road\"}]}}"),
                    "GetIrLights" => json(&format!("{{\"IrLights\":{{\"channel\":0,\"state\":\"{}\"}}}}", ir.lock().unwrap())),
                    "SetIrLights" => {
                        let s = body.split("\"state\":\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("?");
                        *ir.lock().unwrap() = s.to_string();
                        json("{\"rspCode\":200}")
                    }
                    "GetIsp" => json("{\"Isp\":{\"channel\":0,\"dayNight\":\"Auto\",\"antiFlicker\":\"Off\"}}"),
                    "GetWhiteLed" => json("{\"WhiteLed\":{\"LightingSchedule\":{\"EndHour\":6,\"StartHour\":18},\"bright\":100,\"channel\":0,\"mode\":1,\"state\":0}}"),
                    "Snap" => {
                        std::thread::sleep(o.snap_delay);
                        if o.snap_ok { pic } else { b"{\"error\":1}".to_vec() }
                    }
                    _ => json("{\"rspCode\":200}"),
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    out.len()
                );
                let _ = s.write_all(&out);
            });
        }
    });
    Fake { addr, log, ir }
}

fn good() -> Opts {
    Opts {
        login_ok: true,
        snap_ok: true,
        ..Opts::default()
    }
}

fn config(roof: &Fake, other: &Fake, dir: &std::path::Path) -> Config {
    let mut c = Config::new("admin", "pw\"x");
    c.scheme = "http".into();
    c.roof = roof.addr.clone();
    c.others = vec![("south".into(), other.addr.clone())];
    c.snap_dir = dir.to_path_buf();
    c.move_wait = Duration::ZERO;
    c.focus_wait = Duration::ZERO;
    c.light_wait = Duration::ZERO;
    c.night_override = Some(false);
    c
}

fn goto_ids(f: &Fake) -> Vec<String> {
    f.commands()
        .iter()
        .filter(|l| l.starts_with("PtzCtrl"))
        .map(|l| {
            l.split("\"id\":")
                .nth(1)
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .to_string()
        })
        .collect()
}

// Tests [@ANCHOR: seplos_rs_snap_compact]
// Tests [@ANCHOR: seplos_rs_snap_string_after]
// Tests [@ANCHOR: seplos_rs_snap_int_after]
// Tests [@ANCHOR: seplos_rs_snap_object_after]
// Tests [@ANCHOR: seplos_rs_snap_json_escape]
// Tests [@ANCHOR: seplos_rs_snap_curl]
// Tests [@ANCHOR: seplos_rs_snap_login]
// Tests [@ANCHOR: seplos_rs_snap_call]
// Tests [@ANCHOR: seplos_rs_snap_snap]
// Tests [@ANCHOR: seplos_rs_snap_light_name]
// Tests [@ANCHOR: seplos_rs_snap_run_json]
// Tests [@ANCHOR: seplos_rs_snap_config_from_text]
// Tests [@ANCHOR: seplos_rs_snap_clean]
// Tests [@ANCHOR: seplos_rs_snap_downscale]
// Tests [@ANCHOR: seplos_rs_snap_roof]
// Tests [@ANCHOR: seplos_rs_snap_others]
// Tests [@ANCHOR: seplos_rs_snap_finish]
// Tests [@ANCHOR: seplos_rs_snap_collect]
// Tests [@ANCHOR: seplos_rs_snap_light]
// Tests [@ANCHOR: seplos_rs_snap_config]
// Tests [@ANCHOR: seplos_rs_snap_shot]
// Tests [@ANCHOR: seplos_rs_snap_run_record]
// Tests [@ANCHOR: seplos_rs_snap_client]
// Tests [@ANCHOR: seplos_rs_snap_saved]
// Tests [@ANCHOR: seplos_rs_snap_run]
// Tests [@ANCHOR: seplos_rs_snap_save]
// Tests [@ANCHOR: seplos_rs_snap_utc_stamp]
#[test]
fn a_day_run_saves_every_camera_and_returns_the_roof_camera() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    let r = snapshot::run(&config(&roof, &other, d.path()), "emergency_start");
    assert_eq!(r.saved(), 3, "{:?}", r.shots);
    assert_eq!(r.light, "none");
    assert_eq!(
        goto_ids(&roof),
        ["4", "3", "5"],
        "antenna, panels, then home"
    );
    assert_eq!(roof.count("SetIrLights"), 0);
    let f = r.shots[0].file.clone().unwrap();
    assert!(f.ends_with("-emergency_start-roof_starlink.jpg"), "{f}");
    assert_eq!(f.matches('/').count(), 3, "YYYY/MM/DD/name: {f}");
    assert_eq!(&f[..4], &r.utc[..4]);
    assert!(d.path().join(&f).exists());
    let small = image::open(d.path().join(r.shots[0].small.clone().unwrap())).unwrap();
    assert_eq!((small.width(), small.height()), (1280, 640));
    let idx = std::fs::read_to_string(d.path().join("index.jsonl")).unwrap();
    assert_eq!(idx.lines().count(), 1);
    assert!(idx.contains("\"reason\":\"emergency_start\"") && idx.contains("roof_solar"));
    // The password with a quote in it was sent escaped.
    assert!(roof.commands()[0].contains("pw\\\"x"));
    assert_eq!(
        snapshot::utc_stamp(1_797_638_400 + 3723),
        "20261219T010203Z"
    );
}

// Tests [@ANCHOR: seplos_rs_snap_set_light]
// Tests [@ANCHOR: seplos_rs_snap_restore_light]
#[test]
fn a_night_run_lights_the_roof_only_for_the_shots() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&roof, &other, d.path());
    c.night_override = Some(true);
    let r = snapshot::run(&c, "probe");
    assert_eq!(r.light, "ir_auto");
    assert!(r.night);
    let cmds = roof.commands();
    let on = cmds
        .iter()
        .position(|l| l.contains("\"state\":\"Auto\""))
        .unwrap();
    let off = cmds
        .iter()
        .position(|l| l.starts_with("SetIrLights") && l.contains("\"Off\""))
        .unwrap();
    let first_snap = cmds.iter().position(|l| l.starts_with("Snap")).unwrap();
    assert!(on < first_snap && first_snap < off);
    assert_eq!(*roof.ir.lock().unwrap(), "Off");
    assert!(std::fs::read_to_string(d.path().join("index.jsonl"))
        .unwrap()
        .contains("\"light\":\"ir_auto\""));
}

#[test]
fn the_light_is_restored_even_when_the_shot_fails() {
    let roof = serve(Opts {
        snap_ok: false,
        ..good()
    });
    let other = serve(good());
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&roof, &other, d.path());
    c.night_override = Some(true);
    let r = snapshot::run(&c, "emergency_end");
    assert_eq!(r.saved(), 1, "only the other camera: {:?}", r.shots);
    assert_eq!(*roof.ir.lock().unwrap(), "Off");
    assert_eq!(goto_ids(&roof).last().map(String::as_str), Some("5"));
}

#[test]
fn a_refused_login_does_nothing_to_the_camera() {
    let roof = serve(Opts {
        login_ok: false,
        snap_ok: true,
        ..Opts::default()
    });
    let other = serve(good());
    let d = tempfile::tempdir().unwrap();
    let r = snapshot::run(&config(&roof, &other, d.path()), "manual");
    assert_eq!(r.saved(), 1);
    assert!(r.shots[0]
        .error
        .as_deref()
        .unwrap()
        .contains("login refused"));
    assert_eq!(roof.commands().len(), 1, "only the login");
}

#[test]
fn cameras_that_are_down_fail_fast_and_the_run_still_ends() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&roof, &other, d.path());
    c.roof = "127.0.0.1:1".into();
    c.others = vec![("south".into(), "127.0.0.1:1".into())];
    let t = Instant::now();
    let r = snapshot::run(&c, "manual");
    assert_eq!(r.saved(), 0);
    assert!(t.elapsed() < Duration::from_secs(10));
    assert!(!snapshot::wait_for_cameras(&c, Duration::from_secs(1)));
    let idx = std::fs::read_to_string(d.path().join("index.jsonl")).unwrap();
    assert!(idx.contains("curl exit 7"), "{idx}");
}

#[test]
fn a_slow_camera_is_cut_off_at_the_budget_and_still_restored() {
    let roof = serve(Opts {
        snap_delay: Duration::from_secs(6),
        ..good()
    });
    let other = serve(good());
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&roof, &other, d.path());
    c.night_override = Some(true);
    c.budget = Duration::from_secs(2);
    let t = Instant::now();
    let r = snapshot::run(&c, "emergency_start");
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    assert_eq!(
        r.shots
            .iter()
            .filter(|s| s.camera.starts_with("roof") && s.file.is_some())
            .count(),
        0
    );
    assert_eq!(*roof.ir.lock().unwrap(), "Off");
    assert_eq!(goto_ids(&roof).last().map(String::as_str), Some("5"));
}

// Tests [@ANCHOR: seplos_rs_snap_wait_cameras]
#[test]
fn waiting_for_cameras_returns_once_one_answers() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    assert!(snapshot::wait_for_cameras(
        &config(&roof, &other, d.path()),
        Duration::from_secs(5)
    ));
}

// Tests [@ANCHOR: seplos_rs_snap_test_lighting]
#[test]
fn test_lighting_takes_the_antenna_under_each_light_and_restores_everything() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    let r = snapshot::test_lighting(&config(&roof, &other, d.path()));
    let names: Vec<_> = r.shots.iter().map(|s| s.camera.as_str()).collect();
    assert_eq!(
        names,
        [
            "roof_starlink_none",
            "roof_starlink_ir_auto",
            "roof_starlink_ir_auto_bw",
            "roof_starlink_led"
        ]
    );
    assert_eq!(r.saved(), 4);
    assert_eq!(*roof.ir.lock().unwrap(), "Off");
    let cmds = roof.commands();
    assert!(cmds
        .iter()
        .any(|l| l.starts_with("SetIsp") && l.contains("Black&White")));
    assert!(cmds
        .iter()
        .any(|l| l.starts_with("SetIsp") && l.contains("\"dayNight\":\"Auto\"")));
    assert!(cmds
        .iter()
        .any(|l| l.starts_with("SetWhiteLed") && l.contains("\"state\":1")));
    let last_led = cmds
        .iter()
        .rev()
        .find(|l| l.starts_with("SetWhiteLed"))
        .unwrap();
    assert!(last_led.contains("\"state\":0") && last_led.contains("\"mode\":1"));
    assert_eq!(goto_ids(&roof).last().map(String::as_str), Some("5"));
    assert_eq!(other.commands().len(), 0, "other cameras are not touched");
}

// Tests [@ANCHOR: seplos_rs_snap_rotate]
#[test]
fn rotation_drops_old_pictures_then_the_oldest_over_the_size_cap() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&roof, &other, d.path());
    let now = 1_800_000_000_u64;
    let mk = |day: &str, name: &str, age_days: u64, size: usize| {
        let dir = d.path().join(day);
        std::fs::create_dir_all(&dir).unwrap();
        let f = std::fs::File::create(dir.join(name)).unwrap();
        f.set_len(size as u64).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(now - age_days * 86_400))
            .unwrap();
    };
    mk("2026/01/01", "a.jpg", 30, 100);
    mk("2026/02/01", "b.jpg", 5, 100);
    mk("2026/02/02", "c.jpg", 4, 100);
    mk("2026/02/03", "d.jpg", 1, 100);
    std::fs::write(
        d.path().join("index.jsonl"),
        "{\"shots\":[{\"file\":\"2026/01/01/a.jpg\"}]}\n{\"shots\":[{\"file\":\"2026/02/03/d.jpg\"}]}\n",
    )
    .unwrap();
    c.keep_days = 14;
    c.keep_bytes = 250;
    snapshot::rotate(&c, now);
    assert!(!d.path().join("2026/01/01/a.jpg").exists(), "too old");
    assert!(
        !d.path().join("2026/01").exists(),
        "empty directory removed"
    );
    assert!(
        !d.path().join("2026/02/01/b.jpg").exists(),
        "oldest over the cap"
    );
    assert!(d.path().join("2026/02/02/c.jpg").exists());
    assert!(d.path().join("2026/02/03/d.jpg").exists());
    let idx = std::fs::read_to_string(d.path().join("index.jsonl")).unwrap();
    assert_eq!(idx.lines().count(), 1);
    assert!(idx.contains("d.jpg"));
}

// Tests [@ANCHOR: seplos_rs_snap_preset_id]
#[test]
fn preset_ids_are_found_by_name() {
    let a = "{\"table\":[{\"enable\":1,\"id\":7,\"name\":\"Starlink antenna\"},{\"id\":2,\"name\":\"Mount Shasta\"}]}";
    assert_eq!(snapshot::preset_id(a, "Starlink antenna"), Some(7));
    assert_eq!(snapshot::preset_id(a, "Mount Shasta"), Some(2));
    assert_eq!(snapshot::preset_id(a, "nope"), None);
    let c = Config::from_text(
        "user=admin\npassword=\"a=b\"\nindoor=off\nnight_light=led\nkeep_gb=1.5\nports=1\n",
    )
    .unwrap();
    assert_eq!(c.password, "a=b");
    assert_eq!(c.others.len(), 2);
    assert_eq!(c.keep_bytes, 1_500_000_000);
    assert!(Config::from_text("user=x\n").is_err());
}

// Tests [@ANCHOR: seplos_rs_site_snapshot_main]
// Tests [@ANCHOR: seplos_rs_site_snapshot_args]
#[test]
fn the_program_exits_2_without_a_readable_config() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_site_snapshot"))
        .args(["--config", "/nonexistent/cameras.env"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn the_roof_returns_to_the_configured_home_preset() {
    let (roof, other) = (serve(good()), serve(good()));
    let d = tempfile::tempdir().unwrap();
    let mut c = config(&roof, &other, d.path());
    assert_eq!(c.home_preset, "Road");
    c.home_preset = "Mount Shasta".into();
    snapshot::run(&c, "manual");
    assert_eq!(goto_ids(&roof).last().map(String::as_str), Some("2"));
    assert_eq!(
        Config::from_text("user=a\npassword=b\nhome_preset=Mount Shasta\n")
            .unwrap()
            .home_preset,
        "Mount Shasta"
    );
}
