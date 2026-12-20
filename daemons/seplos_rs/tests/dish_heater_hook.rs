// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `hooks/dish_heater` helper, run against a fake `starlink-dish` (the real dish is never touched).

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Run `dish_heater <args>` with a fake CLI that logs its arguments and prints `reply`, exiting `rc`.
fn run(args: &[&str], reply: &str, rc: i32) -> Res<(Option<i32>, String, String)> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("log");
    let fake = dir.path().join("starlink-dish");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$@\" >> {}\necho '{reply}'\nexit {rc}\n",
            log.display()
        ),
    )?;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))?;
    let out = Command::new("sh")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/hooks/dish_heater"))
        .args(args)
        .env("SEPLOS_STARLINK_DISH", &fake)
        .output()?;
    Ok((
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        std::fs::read_to_string(&log).unwrap_or_default(),
    ))
}

// Tests [@ANCHOR: seplos_rs_dish_heater_hook]
#[test]
fn set_calls_the_cli_with_the_mode_and_passes_its_failure_on() -> Res<()> {
    let (rc, _, log) = run(&["set", "auto"], "{}", 0)?;
    assert_eq!(
        (rc, log.as_str()),
        (Some(0), "set-snow-melt auto --yes-really\n")
    );
    let (rc, _, log) = run(&["set", "off"], "{}", 0)?;
    assert_eq!(
        (rc, log.as_str()),
        (Some(0), "set-snow-melt off --yes-really\n")
    );
    assert_eq!(run(&["set", "off"], "{}", 1)?.0, Some(1));
    // Only auto and off exist: never `on` (always heating), never anything else.
    for bad in [&["set", "on"][..], &["set"], &["bogus"], &[]] {
        let (rc, _, log) = run(bad, "{}", 0)?;
        assert_eq!((rc, log.as_str()), (Some(2), ""), "{bad:?}");
    }
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_dish_heater_hook]
#[test]
fn power_prints_the_watts_or_nothing() -> Res<()> {
    let (rc, out, _) = run(
        &["power"],
        r#"{"connected":true,"power_w":31.5,"power_avg_w":30.0}"#,
        0,
    )?;
    assert_eq!((rc, out.as_str()), (Some(0), "31.5\n"));
    let (rc, out, _) = run(&["power"], r#"{"power_w":null}"#, 0)?;
    assert_eq!((rc, out.as_str()), (Some(0), ""));
    assert_eq!(run(&["power"], "{}", 1)?.0, Some(1));
    Ok(())
}
