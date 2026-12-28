// SPDX-License-Identifier: AGPL-3.0-or-later
//! The status report: one JSON file in the relay's spool directory every five minutes and at every emergency change
//! (hams_com `docs/proposals/RELAY_STATUS_UPLINK.md`). The site's relay sends the files to hams.com over its own uplink; this
//! program has no key and no connection of its own. Everything here fails soft: a missing spool directory, board or dish tool
//! only leaves something out of the report.

use crate::history::Date;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Seconds between periodic reports.
pub const REPORT_INTERVAL_SECS: u64 = 300;

/// One event line of a report.
// [@ANCHOR: seplos_rs_status_event_struct]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// `info` or `warning`.
    pub level: &'static str,
    /// What happened, at most 500 characters.
    pub text: String,
}

/// What the report says about the battery and the controller. The battery numbers are absent while the BMS does not answer.
// [@ANCHOR: seplos_rs_status_snapshot_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Battery readings: state of charge %, current A (negative discharging), voltage V.
    pub battery: Option<(f32, f32, f32)>,
    /// Lowest and highest battery temperature, degrees C, when the BMS sent any.
    pub temps: Option<(f32, f32)>,
    /// In an emergency or a test window.
    pub emergency: bool,
    /// Why (`battery`, `starlink-down`, joined by `+`); empty when not in an emergency.
    pub reason: String,
    /// The system clock can be trusted.
    pub clock_trusted: bool,
    /// Seconds since this program started.
    pub uptime_s: u64,
    /// The last read failure, empty when the last read worked.
    pub last_error: String,
}

/// Optional facts from tools that may not be installed.
// [@ANCHOR: seplos_rs_status_extras_struct]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extras {
    /// State of relay 15 and 16 of the Waveshare board.
    pub relay_15: Option<bool>,
    /// See `relay_15`.
    pub relay_16: Option<bool>,
    /// A one-line summary of the dish.
    pub dish: Option<String>,
}

// [@ANCHOR: seplos_rs_status_iso_utc]
/// A unix time as `2026-12-19T10:05:00Z`.
pub fn iso_utc(unix: u64) -> String {
    let date = Date::from_days((unix / 86_400) as i64);
    let s = unix % 86_400;
    format!("{date}T{:02}:{:02}:{:02}Z", s / 3600, s % 3600 / 60, s % 60)
}

// [@ANCHOR: seplos_rs_status_quote]
/// `text` as a JSON string literal.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// [@ANCHOR: seplos_rs_status_render]
/// The report at unix time `now` as JSON text, in the shape hams.com takes (`RELAY_STATUS_API.md`).
pub fn render(now: u64, s: &Snapshot, extras: &Extras, events: &[Event]) -> String {
    let mut metrics = Vec::new();
    if let Some((soc, current, voltage)) = s.battery {
        for (key, value, places) in [
            ("soc", soc, 1),
            ("current", current, 2),
            ("voltage", voltage, 2),
        ] {
            if value.is_finite() {
                metrics.push(format!("\"{key}\":{value:.places$}"));
            }
        }
    }
    if let Some((lo, hi)) = s.temps {
        for (key, value) in [("temp_min", lo), ("temp_max", hi)] {
            if value.is_finite() {
                metrics.push(format!("\"{key}\":{value:.1}"));
            }
        }
    }
    metrics.push(format!("\"emergency\":{}", s.emergency));
    metrics.push(format!("\"reason\":{}", quote(&s.reason)));
    metrics.push(format!("\"clock_trusted\":{}", s.clock_trusted));
    for (key, state) in [("relay_15", extras.relay_15), ("relay_16", extras.relay_16)] {
        if let Some(on) = state {
            metrics.push(format!("\"{key}\":{on}"));
        }
    }
    if let Some(dish) = &extras.dish {
        metrics.push(format!("\"dish\":{}", quote(dish)));
    }
    metrics.push(format!("\"uptime_s\":{}", s.uptime_s));
    metrics.push(format!(
        "\"last_error\":{}",
        quote(&s.last_error.chars().take(200).collect::<String>())
    ));
    let time = iso_utc(now);
    let events: Vec<String> = events
        .iter()
        .map(|e| {
            format!(
                "{{\"time\":\"{time}\",\"level\":\"{}\",\"text\":{}}}",
                e.level,
                quote(&e.text.chars().take(500).collect::<String>())
            )
        })
        .collect();
    format!(
        "{{\"time\":\"{time}\",\"kind\":\"status\",\"versions\":{{\"seplos_rs\":\"{}\"}},\"metrics\":{{{}}},\"events\":[{}]}}",
        env!("CARGO_PKG_VERSION"),
        metrics.join(","),
        events.join(",")
    )
}

// [@ANCHOR: seplos_rs_status_write_spool]
/// Puts `report` in the relay's spool `dir` as `<unix ms, 13 digits>-status.json`, written under a `.tmp` name and renamed so the
/// relay never reads half a file. A directory that does not exist (no relay on this machine) is not an error: nothing is written.
pub fn write_spool(dir: &Path, unix_ms: u64, report: &str) -> std::io::Result<Option<PathBuf>> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let mut ms = unix_ms;
    let path = loop {
        let path = dir.join(format!("{ms:013}-status.json"));
        if !path.exists() {
            break path;
        }
        ms += 1;
    };
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, report)?;
    std::fs::rename(&tmp, &path)?;
    Ok(Some(path))
}

// [@ANCHOR: seplos_rs_status_relay_states]
/// The states of channels `want` (1 to 30) from `waveshare-relay status --json` output `{"relays":[false,true,...]}`.
pub fn relay_states(json: &str, want: &[usize]) -> Vec<Option<bool>> {
    let list = json
        .split_once("\"relays\"")
        .and_then(|(_, rest)| rest.split_once('['))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list.split(',').map(str::trim).collect::<Vec<_>>())
        .unwrap_or_default();
    want.iter()
        .map(|ch| match list.get(ch - 1).copied() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        })
        .collect()
}

// [@ANCHOR: seplos_rs_status_dish_summary]
/// The first non-empty line of the dish tool's output, at most 64 characters, as the dish summary; `None` when there is none.
pub fn dish_summary(output: &str) -> Option<String> {
    let line = output.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().filter(|c| !c.is_control()).take(64).collect())
}

// [@ANCHOR: seplos_rs_status_capture]
/// Runs `program args` by full path and returns its stdout when it exits 0 within `timeout`; a missing program, a failure or a hang
/// (killed through its handle) is `None`.
pub fn capture(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    if !Path::new(program).is_file() {
        return None;
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
                return Some(out);
            }
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
}

// [@ANCHOR: seplos_rs_status_extras]
/// Reads the relay board's channels 15 and 16 and the dish's state with the two tools, each optional.
pub fn extras(waveshare_relay: &str, starlink_dish: &str) -> Extras {
    let timeout = Duration::from_secs(10);
    let relays = capture(waveshare_relay, &["status", "--json"], timeout)
        .map(|out| relay_states(&out, &[15, 16]))
        .unwrap_or_default();
    Extras {
        relay_15: relays.first().copied().flatten(),
        relay_16: relays.get(1).copied().flatten(),
        dish: capture(starlink_dish, &["status"], timeout).and_then(|o| dish_summary(&o)),
    }
}

/// Decides when a report is due: every [`REPORT_INTERVAL_SECS`], and at once when the emergency state changes.
// [@ANCHOR: seplos_rs_status_schedule_struct]
#[derive(Debug, Default)]
pub struct Schedule {
    last: Option<Instant>,
    was_emergency: Option<bool>,
}

impl Schedule {
    // [@ANCHOR: seplos_rs_status_schedule_due]
    /// Whether a report is due now; `emergency` is the state after this poll. Returns the change as an event when it moved (the
    /// first poll after start only records the state), and marks the report as made.
    pub fn due(&mut self, emergency: bool, reason: &str) -> Option<Option<Event>> {
        let changed = self.was_emergency.is_some_and(|was| was != emergency);
        self.was_emergency = Some(emergency);
        let periodic = self
            .last
            .is_none_or(|t| t.elapsed().as_secs() >= REPORT_INTERVAL_SECS);
        if !changed && !periodic {
            return None;
        }
        self.last = Some(Instant::now());
        let event = changed.then(|| {
            if emergency {
                Event {
                    level: "warning",
                    text: format!("emergency entered: {reason}"),
                }
            } else {
                Event {
                    level: "info",
                    text: "emergency left".to_string(),
                }
            }
        });
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        Snapshot {
            battery: Some((71.46, -12.254, 52.4)),
            temps: Some((-4.96, 3.0)),
            emergency: false,
            reason: String::new(),
            clock_trusted: true,
            uptime_s: 864_000,
            last_error: String::new(),
        }
    }

    // Tests [@ANCHOR: seplos_rs_status_iso_utc]
    #[test]
    fn a_unix_time_is_iso_8601_utc() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_797_674_700), "2026-12-19T10:05:00Z");
        assert_eq!(iso_utc(1_782_000_000), "2026-06-21T00:00:00Z");
    }

    // Tests [@ANCHOR: seplos_rs_status_render]
    // Tests [@ANCHOR: seplos_rs_status_quote]
    #[test]
    fn the_report_has_the_shape_hams_com_takes() {
        let extras = Extras {
            relay_15: Some(false),
            relay_16: Some(true),
            dish: Some("online".into()),
        };
        let text = render(
            1_797_674_700,
            &snap(),
            &extras,
            &[Event {
                level: "warning",
                text: "say \"hi\"\n".into(),
            }],
        );
        assert_eq!(
            text,
            concat!(
                r#"{"time":"2026-12-19T10:05:00Z","kind":"status","versions":{"seplos_rs":""#,
                env!("CARGO_PKG_VERSION"),
                r#""},"metrics":{"soc":71.5,"current":-12.25,"voltage":52.40,"temp_min":-5.0,"temp_max":3.0,"emergency":false,"reason":"","clock_trusted":true,"#,
                r#""relay_15":false,"relay_16":true,"dish":"online","uptime_s":864000,"last_error":""},"#,
                r#""events":[{"time":"2026-12-19T10:05:00Z","level":"warning","text":"say \"hi\"\n"}]}"#
            )
        );
        // No BMS answer and no tools: those keys are simply absent.
        let bare = Snapshot {
            battery: None,
            temps: None,
            emergency: true,
            reason: "battery+starlink-down".into(),
            last_error: "read failed".into(),
            ..snap()
        };
        let text = render(0, &bare, &Extras::default(), &[]);
        assert!(text.contains(r#""metrics":{"emergency":true,"reason":"battery+starlink-down","clock_trusted":true,"uptime_s":864000,"last_error":"read failed"}"#), "{text}");
        assert!(
            !text.contains("soc")
                && !text.contains("relay_")
                && !text.contains("dish")
                && text.ends_with(r#""events":[]}"#)
        );
    }

    // Tests [@ANCHOR: seplos_rs_status_write_spool]
    #[test]
    fn the_report_is_written_atomically_under_a_name_that_sorts_in_time_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = write_spool(dir.path(), 1_797_674_700_000, "{\"a\":1}")
            .expect("io")
            .expect("written");
        let b = write_spool(dir.path(), 1_797_674_700_000, "{\"b\":1}")
            .expect("io")
            .expect("written");
        assert_eq!(
            a.file_name().and_then(|n| n.to_str()),
            Some("1797674700000-status.json")
        );
        assert_eq!(
            b.file_name().and_then(|n| n.to_str()),
            Some("1797674700001-status.json"),
            "same millisecond: next name"
        );
        assert_eq!(std::fs::read_to_string(&a).expect("read"), "{\"a\":1}");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("dir")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 2, "no .tmp left behind");
        // No relay here: nothing is written, nothing fails.
        assert_eq!(
            write_spool(&dir.path().join("absent"), 1, "{}").expect("io"),
            None
        );
    }

    // Tests [@ANCHOR: seplos_rs_status_relay_states]
    #[test]
    fn channels_15_and_16_are_read_from_the_boards_json() {
        let mut relays = vec!["false"; 30];
        relays[15] = "true";
        let json = format!("{{\"relays\":[{}]}}", relays.join(","));
        assert_eq!(relay_states(&json, &[15, 16]), [Some(false), Some(true)]);
        assert_eq!(relay_states("{\"relays\":[true]}", &[15, 16]), [None, None]);
        assert_eq!(relay_states("garbage", &[15]), [None]);
    }

    // Tests [@ANCHOR: seplos_rs_status_dish_summary]
    #[test]
    fn the_dish_summary_is_the_first_line_cut_to_64_characters() {
        assert_eq!(
            dish_summary("\n  online \nsecond"),
            Some("online".to_string())
        );
        assert_eq!(dish_summary(&"x".repeat(100)).map(|s| s.len()), Some(64));
        assert_eq!(dish_summary("  \n"), None);
    }

    // Tests [@ANCHOR: seplos_rs_status_capture]
    // Tests [@ANCHOR: seplos_rs_status_extras]
    #[test]
    fn a_missing_failing_or_hung_tool_leaves_its_key_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            p.to_string_lossy().into_owned()
        };
        let board = script("board", "#!/bin/sh\necho '{\"relays\":[false,false,false,false,false,false,false,false,false,false,false,false,false,false,true,false]}'\n");
        let dish = script("dish", "#!/bin/sh\necho 'online 40 Mbps'\n");
        let e = extras(&board, &dish);
        assert_eq!(
            (e.relay_15, e.relay_16, e.dish.as_deref()),
            (Some(true), Some(false), Some("online 40 Mbps"))
        );
        assert_eq!(
            extras("/nonexistent/board", "/nonexistent/dish"),
            Extras::default()
        );
        let failing = script("failing", "#!/bin/sh\nexit 3\n");
        assert_eq!(capture(&failing, &[], Duration::from_secs(5)), None);
        let hung = script("hung", "#!/bin/sh\nsleep 30\n");
        let started = Instant::now();
        assert_eq!(capture(&hung, &[], Duration::from_millis(300)), None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "a hung tool is killed at the timeout"
        );
    }

    // Tests [@ANCHOR: seplos_rs_status_schedule_due]
    #[test]
    fn a_report_is_due_at_start_every_five_minutes_and_when_the_emergency_changes() {
        let mut s = Schedule::default();
        let event = s.due(false, "").expect("first report at start");
        assert!(event.is_none(), "the start only records the state");
        assert!(s.due(false, "").is_none(), "nothing five minutes before");
        let entered = s
            .due(true, "battery")
            .expect("a change is reported at once");
        assert_eq!(
            entered,
            Some(Event {
                level: "warning",
                text: "emergency entered: battery".into()
            })
        );
        assert!(s.due(true, "battery").is_none());
        let left = s.due(false, "").expect("and so is leaving");
        assert_eq!(
            left,
            Some(Event {
                level: "info",
                text: "emergency left".into()
            })
        );
        // Five minutes on, a periodic report with no event.
        s.last = Instant::now().checked_sub(Duration::from_secs(REPORT_INTERVAL_SECS + 1));
        let periodic = s.due(false, "").expect("periodic");
        assert!(periodic.is_none());
    }
}
