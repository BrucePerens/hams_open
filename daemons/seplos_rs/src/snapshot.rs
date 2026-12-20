// SPDX-License-Identifier: AGPL-3.0-or-later
//! `site_snapshot`: JPEG snapshots of the Macdoel Reolink cameras, taken when the cameras are
//! powered (just before an emergency cuts the network, after it ends, in test windows) and kept
//! under a size-capped rotation. The cameras are reached through the `curl` program (their HTTPS
//! certificate is self-signed) and the Reolink HTTP API.

use crate::history::Date;
use crate::sun;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// [@ANCHOR: seplos_rs_snap_light]
/// Which illumination the roof camera uses for night shots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    /// Camera as it is.
    None,
    /// IR illuminator on Auto.
    Ir,
    /// IR illuminator on Auto and the day/night mode forced to black and white.
    IrBw,
    /// The white LED floodlight on.
    Led,
}

impl Light {
    // [@ANCHOR: seplos_rs_snap_light_name]
    /// Name recorded in the index.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ir => "ir_auto",
            Self::IrBw => "ir_auto_bw",
            Self::Led => "led",
        }
    }
}

// [@ANCHOR: seplos_rs_snap_config]
/// Site and camera settings (the `cameras.env` file, plus defaults for Macdoel).
#[derive(Clone, Debug)]
pub struct Config {
    /// `https` for the cameras, `http` for tests.
    pub scheme: String,
    /// Camera login.
    pub user: String,
    /// Camera password.
    pub password: String,
    /// The roof PTZ camera (host or host:port).
    pub roof: String,
    /// Other cameras as (name, host); one frame each.
    pub others: Vec<(String, String)>,
    /// Where the pictures go.
    pub snap_dir: PathBuf,
    /// Site latitude (decides night).
    pub latitude: f64,
    /// Site longitude.
    pub longitude: f64,
    /// Pictures older than this many days are deleted.
    pub keep_days: u64,
    /// Oldest pictures go while the total is over this many bytes.
    pub keep_bytes: u64,
    /// Total time for the shots of one run.
    pub budget: Duration,
    /// Wait after a preset move.
    pub move_wait: Duration,
    /// Extra wait for focus after the move.
    pub focus_wait: Duration,
    /// Wait after a lighting change.
    pub light_wait: Duration,
    /// Roof lighting at night.
    pub night_light: Light,
    /// Downscaled copies are this wide (0 = none).
    pub small_width: u32,
    /// Roof preset the camera is returned to.
    pub home_preset: String,
    /// Treat it as night (`Some(true)`) or day regardless of the sun; tests and manual runs.
    pub night_override: Option<bool>,
}

impl Config {
    /// Macdoel defaults with the given login.
    pub fn new(user: &str, password: &str) -> Self {
        let o = |n: &str, h: &str| (n.to_string(), h.to_string());
        Self {
            scheme: "https".into(),
            user: user.into(),
            password: password.into(),
            roof: "192.168.11.227".into(),
            others: vec![
                o("south", "192.168.11.201"),
                o("north", "192.168.11.205"),
                o("indoor", "192.168.11.237"),
            ],
            snap_dir: PathBuf::from("/var/lib/seplos_rs/snaps"),
            latitude: 41.83,
            longitude: -121.92,
            keep_days: 14,
            keep_bytes: 2_000_000_000,
            budget: Duration::from_secs(60),
            move_wait: Duration::from_secs(7),
            focus_wait: Duration::from_secs(3),
            light_wait: Duration::from_secs(2),
            night_light: Light::Ir,
            small_width: 1280,
            home_preset: "Road".into(),
            night_override: None,
        }
    }

    // [@ANCHOR: seplos_rs_snap_config_from_text]
    /// Read `key=value` lines (`user`, `password`, `scheme`, `roof`, `south`, `north`, `indoor`
    /// (a host, or `off`), `latitude`, `longitude`, `keep_days`, `keep_gb`, `night_light`
    /// (`ir`, `led`, `none`), `night` (`yes`/`no`: ignore the sun), `budget`, `move_wait`, `focus_wait`, `home_preset`); unknown keys are ignored.
    pub fn from_text(text: &str) -> Result<Self, String> {
        let mut c = Self::new("", "");
        let num = |k: &str, v: &str| v.parse::<f64>().map_err(|_| format!("{k}: not a number"));
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim().trim_matches('"'));
            match k {
                "user" => c.user = v.into(),
                "password" => c.password = v.into(),
                "scheme" => c.scheme = v.into(),
                "roof" => c.roof = v.into(),
                "south" | "north" | "indoor" => {
                    c.others.retain(|(n, _)| n != k);
                    if v != "off" {
                        c.others.push((k.into(), v.into()));
                    }
                }
                "latitude" => c.latitude = num(k, v)?,
                "longitude" => c.longitude = num(k, v)?,
                "keep_days" => c.keep_days = num(k, v)? as u64,
                "keep_gb" => c.keep_bytes = (num(k, v)? * 1e9) as u64,
                "budget" => c.budget = Duration::from_secs_f64(num(k, v)?),
                "move_wait" => c.move_wait = Duration::from_secs_f64(num(k, v)?),
                "home_preset" => c.home_preset = v.into(),
                "focus_wait" => c.focus_wait = Duration::from_secs_f64(num(k, v)?),
                "night" => c.night_override = Some(v == "yes"),
                "night_light" => {
                    c.night_light = match v {
                        "ir" => Light::Ir,
                        "led" => Light::Led,
                        "none" => Light::None,
                        _ => return Err("night_light: ir, led or none".into()),
                    }
                }
                _ => {}
            }
        }
        if c.user.is_empty() || c.password.is_empty() {
            return Err("user and password are required".into());
        }
        Ok(c)
    }
}

// [@ANCHOR: seplos_rs_snap_shot]
/// One picture (or the failure to get it).
#[derive(Clone, Debug, Default)]
pub struct Shot {
    /// `roof_starlink`, `roof_solar`, `south`, ...
    pub camera: String,
    /// Path relative to the snapshot directory.
    pub file: Option<String>,
    /// The downscaled copy.
    pub small: Option<String>,
    /// Size of the full picture.
    pub bytes: usize,
    /// Why there is no picture.
    pub error: Option<String>,
}

// [@ANCHOR: seplos_rs_snap_run_record]
/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Why it ran (`emergency_start`, ...).
    pub reason: String,
    /// `YYYYMMDDTHHMMSSZ`.
    pub utc: String,
    /// The pictures.
    pub shots: Vec<Shot>,
    /// Roof lighting used (`none`, `ir_auto`, ...), with `+failed` if a setting did not take.
    pub light: String,
    /// Night (sun down) at the site.
    pub night: bool,
    /// Things that went wrong besides a missing picture.
    pub notes: Vec<String>,
}

impl Run {
    /// Number of pictures saved.
    pub fn saved(&self) -> usize {
        self.shots.iter().filter(|s| s.file.is_some()).count()
    }

    // [@ANCHOR: seplos_rs_snap_run_json]
    /// One JSON line for the index.
    pub fn to_json(&self) -> String {
        let q = |s: &str| format!("\"{}\"", json_escape(s));
        let opt = |s: &Option<String>| s.as_deref().map_or("null".into(), q);
        let shots: Vec<String> = self
            .shots
            .iter()
            .map(|s| {
                format!(
                    "{{\"camera\":{},\"file\":{},\"small\":{},\"bytes\":{},\"error\":{}}}",
                    q(&s.camera),
                    opt(&s.file),
                    opt(&s.small),
                    s.bytes,
                    opt(&s.error)
                )
            })
            .collect();
        let notes: Vec<String> = self.notes.iter().map(|n| q(n)).collect();
        format!(
            "{{\"utc\":{},\"reason\":{},\"night\":{},\"light\":{},\"shots\":[{}],\"notes\":[{}]}}",
            q(&self.utc),
            q(&self.reason),
            self.night,
            q(&self.light),
            shots.join(","),
            notes.join(",")
        )
    }
}

// [@ANCHOR: seplos_rs_snap_json_escape]
fn json_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

// [@ANCHOR: seplos_rs_snap_compact]
/// Strip whitespace outside strings so the camera's pretty-printed JSON can be searched.
fn compact(s: &str) -> String {
    let (mut o, mut in_str, mut esc) = (String::new(), false, false);
    for c in s.chars() {
        if in_str {
            o.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            o.push(c);
        } else if !c.is_whitespace() {
            o.push(c);
        }
    }
    o
}

// [@ANCHOR: seplos_rs_snap_string_after]
fn string_after(j: &str, key: &str) -> Option<String> {
    let at = j.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let mut out = String::new();
    let mut it = j[at..].chars();
    while let Some(c) = it.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(it.next()?),
            c => out.push(c),
        }
    }
    None
}

// [@ANCHOR: seplos_rs_snap_int_after]
fn int_after(j: &str, key: &str) -> Option<i64> {
    let at = j.find(&format!("\"{key}\":"))? + key.len() + 3;
    let digits: String = j[at..]
        .chars()
        .enumerate()
        .take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && *c == '-'))
        .map(|(_, c)| c)
        .collect();
    digits.parse().ok()
}

// [@ANCHOR: seplos_rs_snap_object_after]
fn object_after<'a>(j: &'a str, key: &str) -> Option<&'a str> {
    let at = j.find(&format!("\"{key}\":{{"))? + key.len() + 3;
    let (mut depth, mut in_str, mut esc) = (0_i32, false, false);
    for (i, &c) in j.as_bytes()[at..].iter().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&j[at..=at + i]);
                }
            }
            _ => {}
        }
    }
    None
}

// [@ANCHOR: seplos_rs_snap_preset_id]
/// The id of the preset called `name` in a `GetPtzPreset` answer.
pub fn preset_id(answer: &str, name: &str) -> Option<i64> {
    let j = compact(answer);
    let at = j.find(&format!("\"name\":\"{name}\""))?;
    let start = j[..at].rfind('{')?;
    let end = at + j[at..].find('}')?;
    int_after(&j[start..=end], "id")
}

// [@ANCHOR: seplos_rs_snap_client]
/// One logged-in camera with a time limit for everything it is asked.
struct Client<'a> {
    cfg: &'a Config,
    host: String,
    token: String,
    deadline: Instant,
}

// [@ANCHOR: seplos_rs_snap_curl]
fn curl(url: &str, body: Option<&str>, deadline: Instant) -> Result<Vec<u8>, String> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left < Duration::from_millis(500) {
        return Err("time budget used up".into());
    }
    let mut c = Command::new("curl");
    c.args(["-sS", "-k", "--max-time"])
        .arg(format!("{:.1}", left.as_secs_f64().min(20.0)));
    if body.is_some() {
        c.args(["--data-binary", "@-"]);
    }
    c.arg(url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("cannot run curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.unwrap_or("").as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "curl exit {}: {}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn answer_ok(j: &str) -> bool {
    j.contains("\"code\":0") && !j.contains("\"error\"")
}

impl<'a> Client<'a> {
    // [@ANCHOR: seplos_rs_snap_login]
    fn login(cfg: &'a Config, host: &str, deadline: Instant) -> Result<Self, String> {
        let body = format!(
            "[{{\"cmd\":\"Login\",\"param\":{{\"User\":{{\"Version\":\"0\",\"userName\":\"{}\",\"password\":\"{}\"}}}}}}]",
            json_escape(&cfg.user),
            json_escape(&cfg.password)
        );
        let url = format!("{}://{host}/api.cgi?cmd=Login", cfg.scheme);
        let out = curl(&url, Some(&body), deadline).map_err(|e| format!("{host}: {e}"))?;
        let j = compact(&String::from_utf8_lossy(&out));
        let token = object_after(&j, "Token").and_then(|t| string_after(t, "name"));
        match token {
            Some(token) if answer_ok(&j) => Ok(Self {
                cfg,
                host: host.into(),
                token,
                deadline,
            }),
            _ => Err(format!("{host}: login refused")),
        }
    }

    // [@ANCHOR: seplos_rs_snap_call]
    /// Send an API command; the compacted answer when its code is 0.
    fn call(&self, cmd: &str, param: &str) -> Result<String, String> {
        let url = format!(
            "{}://{}/api.cgi?cmd={cmd}&token={}",
            self.cfg.scheme, self.host, self.token
        );
        let body = format!("[{{\"cmd\":\"{cmd}\",\"action\":0,\"param\":{param}}}]");
        let out = curl(&url, Some(&body), self.deadline)
            .map_err(|e| format!("{}: {cmd}: {e}", self.host))?;
        let j = compact(&String::from_utf8_lossy(&out));
        if answer_ok(&j) {
            Ok(j)
        } else {
            Err(format!("{}: {cmd} refused", self.host))
        }
    }

    // [@ANCHOR: seplos_rs_snap_snap]
    fn snap(&self) -> Result<Vec<u8>, String> {
        let rs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let url = format!(
            "{}://{}/cgi-bin/api.cgi?cmd=Snap&channel=0&rs={rs}&token={}",
            self.cfg.scheme, self.host, self.token
        );
        let out =
            curl(&url, None, self.deadline).map_err(|e| format!("{}: snap: {e}", self.host))?;
        if out.len() > 3 && out[..2] == [0xFF, 0xD8] {
            Ok(out)
        } else {
            Err(format!("{}: snap: not a JPEG", self.host))
        }
    }

    fn pause(&self, d: Duration) {
        std::thread::sleep(d.min(self.deadline.saturating_duration_since(Instant::now())));
    }

    fn goto(&self, id: i64) -> Result<(), String> {
        let p = format!("{{\"channel\":0,\"op\":\"ToPos\",\"id\":{id},\"speed\":32}}");
        self.call("PtzCtrl", &p).map(|_| ())
    }
}

// [@ANCHOR: seplos_rs_snap_saved]
/// The roof camera's lighting before we changed it.
#[derive(Debug, Default)]
struct Saved {
    ir: Option<String>,
    led: Option<(i64, i64, i64)>,
    day_night: Option<String>,
}

// [@ANCHOR: seplos_rs_snap_set_light]
/// Switch the roof lighting for a shot, noting each previous setting in `saved` first.
fn set_light(cl: &Client, light: Light, saved: &mut Saved) -> Result<(), String> {
    if matches!(light, Light::Ir | Light::IrBw) {
        let j = cl.call("GetIrLights", "{\"channel\":0}")?;
        saved.ir = object_after(&j, "IrLights").and_then(|o| string_after(o, "state"));
        cl.call(
            "SetIrLights",
            "{\"IrLights\":{\"channel\":0,\"state\":\"Auto\"}}",
        )?;
    }
    if light == Light::IrBw {
        let j = cl.call("GetIsp", "{\"channel\":0}")?;
        saved.day_night = object_after(&j, "Isp").and_then(|o| string_after(o, "dayNight"));
        cl.call(
            "SetIsp",
            "{\"Isp\":{\"channel\":0,\"dayNight\":\"Black&White\"}}",
        )?;
    }
    if light == Light::Led {
        let j = cl.call("GetWhiteLed", "{\"channel\":0}")?;
        if let Some(o) = object_after(&j, "WhiteLed") {
            if let (Some(s), Some(m), Some(b)) = (
                int_after(o, "state"),
                int_after(o, "mode"),
                int_after(o, "bright"),
            ) {
                saved.led = Some((s, m, b));
            }
        }
        cl.call(
            "SetWhiteLed",
            "{\"WhiteLed\":{\"channel\":0,\"state\":1,\"mode\":1,\"bright\":100}}",
        )?;
    }
    if light != Light::None {
        cl.pause(cl.cfg.light_wait);
    }
    Ok(())
}

// [@ANCHOR: seplos_rs_snap_restore_light]
/// Put back what `set_light` changed; every step is tried, and the failures are returned.
fn restore_light(cl: &Client, saved: &mut Saved) -> Vec<String> {
    let mut errs = vec![];
    let mut put = |r: Result<String, String>| {
        if let Err(e) = r {
            errs.push(format!("light restore: {e}"));
        }
    };
    if let Some(s) = saved.ir.take() {
        let p = format!(
            "{{\"IrLights\":{{\"channel\":0,\"state\":\"{}\"}}}}",
            json_escape(&s)
        );
        put(cl.call("SetIrLights", &p));
    }
    if let Some(d) = saved.day_night.take() {
        let p = format!(
            "{{\"Isp\":{{\"channel\":0,\"dayNight\":\"{}\"}}}}",
            json_escape(&d)
        );
        put(cl.call("SetIsp", &p));
    }
    if let Some((s, m, b)) = saved.led.take() {
        let p =
            format!("{{\"WhiteLed\":{{\"channel\":0,\"state\":{s},\"mode\":{m},\"bright\":{b}}}}}");
        put(cl.call("SetWhiteLed", &p));
    }
    errs
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// [@ANCHOR: seplos_rs_snap_utc_stamp]
/// `YYYYMMDDTHHMMSSZ` for a unix time.
pub fn utc_stamp(unix: u64) -> String {
    let d = Date::from_days((unix / 86_400) as i64);
    let s = unix % 86_400;
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        d.year,
        d.month,
        d.day,
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

// [@ANCHOR: seplos_rs_snap_clean]
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

// [@ANCHOR: seplos_rs_snap_save]
/// Write a picture to `YYYY/MM/DD/<utc>-<reason>-<camera>.jpg` and a downscaled copy `...-small.jpg`.
fn save(cfg: &Config, run: &Run, camera: &str, jpeg: &[u8]) -> Shot {
    let utc = &run.utc;
    let rel = format!(
        "{}/{}/{}/{utc}-{}-{}.jpg",
        &utc[0..4],
        &utc[4..6],
        &utc[6..8],
        run.reason,
        clean(camera)
    );
    let mut shot = Shot {
        camera: camera.into(),
        bytes: jpeg.len(),
        ..Shot::default()
    };
    let path = cfg.snap_dir.join(&rel);
    let wrote = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, jpeg));
    if let Err(e) = wrote {
        shot.error = Some(format!("{}: {e}", path.display()));
        return shot;
    }
    shot.file = Some(rel.clone());
    if cfg.small_width > 0 {
        let rel_small = rel.replace(".jpg", "-small.jpg");
        if downscale(jpeg, cfg.small_width, &cfg.snap_dir.join(&rel_small)).is_ok() {
            shot.small = Some(rel_small);
        }
    }
    shot
}

// [@ANCHOR: seplos_rs_snap_downscale]
fn downscale(jpeg: &[u8], width: u32, to: &Path) -> Result<(), String> {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    let img = if img.width() > width {
        let h = (u64::from(img.height()) * u64::from(width) / u64::from(img.width())).max(1);
        img.resize_exact(width, h as u32, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    img.to_rgb8().save(to).map_err(|e| e.to_string())
}

fn failed(camera: &str, e: String) -> Shot {
    Shot {
        camera: camera.into(),
        error: Some(e),
        ..Shot::default()
    }
}

// [@ANCHOR: seplos_rs_snap_roof]
/// Everything about the roof camera in one run: lighting, presets, shots, then restoration.
/// `shots` are (picture name, preset name).
fn roof(cfg: &Config, run: &mut Run, deadline: Instant, light: Light, shots: &[(String, &str)]) {
    let cl = match Client::login(cfg, &cfg.roof, deadline) {
        Ok(c) => c,
        Err(e) => {
            run.shots
                .extend(shots.iter().map(|(cam, _)| failed(cam, e.clone())));
            return;
        }
    };
    let table = cl.call("GetPtzPreset", "{\"channel\":0}");
    let mut saved = Saved::default();
    let mut moved = false;
    run.light = light.name().into();
    if let Err(e) = set_light(&cl, light, &mut saved) {
        run.notes.push(format!("lighting: {e}"));
        run.light = format!("{}+failed", light.name());
    }
    for (cam, preset) in shots {
        let picture = table
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|t| preset_id(t, preset).ok_or_else(|| format!("no preset called {preset}")))
            .and_then(|id| {
                moved = true;
                cl.goto(id)?;
                cl.pause(cl.cfg.move_wait + cl.cfg.focus_wait);
                cl.snap()
            });
        let shot = match picture {
            Ok(j) => save(cfg, run, cam, &j),
            Err(e) => failed(cam, e),
        };
        run.shots.push(shot);
    }
    // Restoration is not held to the shot budget.
    let cl = Client {
        deadline: Instant::now() + Duration::from_secs(20),
        ..cl
    };
    run.notes.extend(restore_light(&cl, &mut saved));
    if moved {
        let home = table
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|t| {
                preset_id(t, &cfg.home_preset).ok_or_else(|| "no home preset".to_string())
            })
            .and_then(|id| cl.goto(id));
        if let Err(e) = home {
            run.notes
                .push(format!("roof not returned to {}: {e}", cfg.home_preset));
        }
    }
}

// [@ANCHOR: seplos_rs_snap_others]
fn others(cfg: &Config, run: &mut Run, deadline: Instant) {
    for (name, host) in &cfg.others {
        let r = Client::login(cfg, host, deadline).and_then(|c| c.snap());
        let shot = match r {
            Ok(j) => save(cfg, run, name, &j),
            Err(e) => failed(name, e),
        };
        run.shots.push(shot);
    }
}

fn new_run(cfg: &Config, reason: &str) -> Run {
    let now = unix_now();
    Run {
        reason: clean(reason),
        utc: utc_stamp(now),
        night: cfg
            .night_override
            .unwrap_or_else(|| !sun::is_up(now as f64, cfg.latitude, cfg.longitude)),
        light: "none".into(),
        ..Run::default()
    }
}

// [@ANCHOR: seplos_rs_snap_run]
/// The two roof presets (night lighting if the sun is down) and one frame from each other camera,
/// within the time budget; the roof camera's lights and position are put back whatever happens.
/// The run is appended to the index and old pictures are rotated away.
pub fn run(cfg: &Config, reason: &str) -> Run {
    let mut r = new_run(cfg, reason);
    let deadline = Instant::now() + cfg.budget;
    let light = if r.night {
        cfg.night_light
    } else {
        Light::None
    };
    let shots = [
        ("roof_starlink".to_string(), "Starlink antenna"),
        ("roof_solar".to_string(), "Solar panels"),
    ];
    roof(cfg, &mut r, deadline, light, &shots);
    others(cfg, &mut r, deadline);
    finish(cfg, &mut r);
    r
}

// [@ANCHOR: seplos_rs_snap_test_lighting]
/// The Starlink antenna shot under each lighting choice, for comparing them at night; the budget
/// is three times the usual one.
pub fn test_lighting(cfg: &Config) -> Run {
    let mut r = new_run(cfg, "test-lighting");
    let deadline = Instant::now() + cfg.budget * 3;
    let mut used = vec![];
    for light in [Light::None, Light::Ir, Light::IrBw, Light::Led] {
        let shots = [(
            format!("roof_starlink_{}", light.name()),
            "Starlink antenna",
        )];
        roof(cfg, &mut r, deadline, light, &shots);
        used.push(light.name());
    }
    r.light = used.join(",");
    finish(cfg, &mut r);
    r
}

// [@ANCHOR: seplos_rs_snap_finish]
fn finish(cfg: &Config, r: &mut Run) {
    let index = cfg.snap_dir.join("index.jsonl");
    let line = format!("{}\n", r.to_json());
    let wrote = std::fs::create_dir_all(&cfg.snap_dir).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&index)
            .and_then(|mut f| f.write_all(line.as_bytes()))
    });
    if let Err(e) = wrote {
        r.notes.push(format!("index: {e}"));
    }
    rotate(cfg, unix_now());
}

// [@ANCHOR: seplos_rs_snap_collect]
fn collect(dir: &Path, out: &mut Vec<(PathBuf, u64, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        match e.metadata() {
            Ok(m) if m.is_dir() => collect(&p, out),
            Ok(m) if p.extension().is_some_and(|x| x == "jpg") => {
                let mtime = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                out.push((p, m.len(), mtime));
            }
            _ => {}
        }
    }
}

// [@ANCHOR: seplos_rs_snap_rotate]
/// Delete pictures older than `keep_days`, then the oldest until the total is within
/// `keep_bytes`; day directories left empty and index lines whose pictures are all gone go too.
pub fn rotate(cfg: &Config, now: u64) {
    let mut files = vec![];
    collect(&cfg.snap_dir, &mut files);
    // The path starts with the date and time, so path order is age order.
    files.sort();
    let cutoff = now.saturating_sub(cfg.keep_days * 86_400);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (p, len, mtime) in &files {
        if *mtime < cutoff || total > cfg.keep_bytes {
            if std::fs::remove_file(p).is_ok() {
                total -= len;
            }
            for d in p.ancestors().skip(1).take(3) {
                let _ = std::fs::remove_dir(d); // only succeeds when empty
            }
        }
    }
    let index = cfg.snap_dir.join("index.jsonl");
    let Ok(text) = std::fs::read_to_string(&index) else {
        return;
    };
    let keep: Vec<&str> = text
        .lines()
        .filter(|l| {
            let mut rest = *l;
            let mut had_files = false;
            while let Some(i) = rest.find("\"file\":\"") {
                rest = &rest[i..];
                had_files = true;
                if string_after(rest, "file").is_some_and(|f| cfg.snap_dir.join(f).exists()) {
                    return true;
                }
                rest = &rest[8..];
            }
            !had_files
        })
        .collect();
    if keep.len() != text.lines().count() {
        let body: String = keep.iter().map(|l| format!("{l}\n")).collect();
        let _ = std::fs::write(&index, body);
    }
}

// [@ANCHOR: seplos_rs_snap_wait_cameras]
/// Wait until the roof camera accepts a login (cameras take a minute or two to boot after the
/// network is restored), for at most `limit`; true if it did.
pub fn wait_for_cameras(cfg: &Config, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    loop {
        let try_until = (Instant::now() + Duration::from_secs(8)).min(end);
        if Client::login(cfg, &cfg.roof, try_until).is_ok() {
            return true;
        }
        if Instant::now() + Duration::from_secs(4) >= end {
            return false;
        }
        std::thread::sleep(Duration::from_secs(4));
    }
}
