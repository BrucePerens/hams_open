// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `hooks/emergency_start` order: load shedding and the network cut first, the pager last
//! and bounded, so a dead uplink cannot stop the loads being shed.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn script(dir: &std::path::Path, name: &str, body: &str) -> Res<std::path::PathBuf> {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n"))?;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
    Ok(p)
}

/// Run the hook with fakes; returns (exit code, log lines in the order the steps ran).
fn run(start_exit: i32, pager: &str) -> Res<(Option<i32>, Vec<String>)> {
    let dir = tempfile::tempdir()?;
    let d = dir.path();
    let log = d.join("log");
    let l = log.display();
    // The hook runs the real network_power from its own directory, so copy both side by side.
    let hooks = d.join("hooks");
    std::fs::create_dir(&hooks)?;
    for n in ["emergency_start", "network_power"] {
        std::fs::copy(
            format!("{}/hooks/{n}", env!("CARGO_MANIFEST_DIR")),
            hooks.join(n),
        )?;
        std::fs::set_permissions(hooks.join(n), std::fs::Permissions::from_mode(0o755))?;
    }
    let es = script(
        d,
        "hams-emergency-start",
        &format!("echo shed >> {l}\nexit {start_exit}"),
    )?;
    let relay = script(d, "waveshare-relay", &format!("echo \"relay $@\" >> {l}"))?;
    let pg = script(
        d,
        "pager-duty",
        &format!(
            "echo pager-begin >> {l}\n{}",
            pager.replace("LOG", &l.to_string())
        ),
    )?;
    let conf = d.join("loads.conf");
    std::fs::write(&conf, "NETWORK_CHANNELS=\"15 16\"\n")?;
    let st = Command::new("sh")
        .arg(hooks.join("emergency_start"))
        .env("SEPLOS_EMERGENCY_START", es)
        .env("SEPLOS_PAGER_DUTY", pg)
        .env("SEPLOS_PAGER_TIMEOUT", "1")
        .env("SEPLOS_LOADS_CONF", conf)
        .env("SEPLOS_WAVESHARE_RELAY", relay)
        .env_remove("NETWORK_CUT_STATE")
        .status()?;
    let lines = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    Ok((st.code(), lines))
}

// Tests [@ANCHOR: seplos_rs_emergency_start_order]
#[test]
fn loads_are_shed_and_the_network_cut_before_the_pager() -> Res<()> {
    let (code, log) = run(0, "")?;
    assert_eq!(code, Some(0));
    assert_eq!(log, ["shed", "relay on 15", "relay on 16", "pager-begin"]);
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_emergency_start_order]
#[test]
fn a_pager_that_hangs_is_killed_and_does_not_fail_the_hook() -> Res<()> {
    // The pager writes `pager-done` only if it is allowed to run for five seconds; the hook's own
    // limit (one second here) must kill it first, and the hook still reports success.
    let (code, log) = run(0, "sleep 5\necho pager-done >> LOG; exit 1")?;
    assert_eq!(code, Some(0));
    assert_eq!(log, ["shed", "relay on 15", "relay on 16", "pager-begin"]);
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_emergency_start_order]
#[test]
fn a_failing_pager_does_not_fail_the_hook_but_a_failed_shed_does() -> Res<()> {
    assert_eq!(run(0, "exit 1")?.0, Some(0));
    let (code, log) = run(3, "")?;
    assert_eq!(code, Some(3), "no network cut after a failed shed");
    assert_eq!(log, ["shed", "pager-begin"]);
    Ok(())
}
