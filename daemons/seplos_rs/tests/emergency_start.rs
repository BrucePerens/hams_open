// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `hooks/emergency_start` order: load shedding and the network cut first, the pager last
//! and bounded, so a dead uplink cannot stop the loads being shed.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// One test thread must not fork while another has a script open for writing: the child would hold the write
/// descriptor until its exec, and executing that script fails with "Text file busy" (seen only under gate load,
/// where the window is long). Scripts are written, and processes spawned, under this lock.
static FORK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Spawn under `FORK_LOCK`, wait outside it.
fn status(cmd: &mut Command) -> Res<std::process::ExitStatus> {
    let child = {
        let _g = FORK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        cmd.spawn()
    };
    Ok(child?.wait()?)
}

fn script(dir: &std::path::Path, name: &str, body: &str) -> Res<std::path::PathBuf> {
    let p = dir.join(name);
    let _g = FORK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n"))?;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
    Ok(p)
}

/// Run the hook with fakes; returns (exit code, log lines in the order the steps ran).
fn run(start_exit: i32, pager: &str) -> Res<(Option<i32>, Vec<String>)> {
    run_with(start_exit, pager, "")
}

/// As `run`, with extra shell in the fake `site_snapshot` after it logs.
fn run_with(start_exit: i32, pager: &str, snap_extra: &str) -> Res<(Option<i32>, Vec<String>)> {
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
    let snap = script(
        d,
        "site_snapshot",
        &format!("echo \"snap $@\" >> {l}\n{snap_extra}"),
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
    let st = status(
        Command::new("sh")
            .arg(hooks.join("emergency_start"))
            .env("SEPLOS_EMERGENCY_START", es)
            .env("SEPLOS_SITE_SNAPSHOT", snap)
            .env("SEPLOS_PAGER_DUTY", pg)
            .env("SEPLOS_PAGER_TIMEOUT", "1")
            .env("SEPLOS_SNAPSHOT_TIMEOUT", "1")
            .env("SEPLOS_LOADS_CONF", conf)
            .env("SEPLOS_WAVESHARE_RELAY", relay)
            .env_remove("NETWORK_CUT_STATE"),
    )?;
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
    assert_eq!(
        log,
        [
            "snap emergency_start",
            "shed",
            "relay on 15",
            "relay on 16",
            "pager-begin"
        ]
    );
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_emergency_start_order]
#[test]
fn a_pager_that_hangs_is_killed_and_does_not_fail_the_hook() -> Res<()> {
    // The pager writes `pager-done` only if it is allowed to run for five seconds; the hook's own
    // limit (one second here) must kill it first, and the hook still reports success.
    let (code, log) = run(0, "sleep 5\necho pager-done >> LOG; exit 1")?;
    assert_eq!(code, Some(0));
    assert_eq!(
        log,
        [
            "snap emergency_start",
            "shed",
            "relay on 15",
            "relay on 16",
            "pager-begin"
        ]
    );
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_emergency_start_order]
#[test]
fn a_failing_pager_does_not_fail_the_hook_but_a_failed_shed_does() -> Res<()> {
    assert_eq!(run(0, "exit 1")?.0, Some(0));
    let (code, log) = run(3, "")?;
    assert_eq!(code, Some(3), "no network cut after a failed shed");
    assert_eq!(log, ["snap emergency_start", "shed", "pager-begin"]);
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_snapshot_hooks]
#[test]
fn a_hung_or_failing_snapshot_never_stops_the_emergency() -> Res<()> {
    let (code, log) = run_with(0, "", "sleep 5\necho snap-done >> LOG_NOT_SET")?;
    assert_eq!(code, Some(0));
    assert_eq!(log[0], "snap emergency_start");
    assert!(log.contains(&"relay on 16".to_string()), "{log:?}");
    let (code, log) = run_with(0, "", "exit 1")?;
    assert_eq!(code, Some(0));
    assert_eq!(log[1], "shed");
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_snapshot_hooks]
#[test]
fn emergency_end_starts_the_snapshot_in_the_background_after_the_network_is_back() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let d = dir.path();
    let log = d.join("log");
    let hooks = d.join("hooks");
    std::fs::create_dir(&hooks)?;
    for n in ["emergency_end", "network_power"] {
        std::fs::copy(
            format!("{}/hooks/{n}", env!("CARGO_MANIFEST_DIR")),
            hooks.join(n),
        )?;
        std::fs::set_permissions(hooks.join(n), std::fs::Permissions::from_mode(0o755))?;
    }
    // The snapshot blocks until the test opens the gate (60 s at most): a hook that waited for it would find the log written.
    let gate = d.join("gate");
    let snap = script(
        d,
        "site_snapshot",
        &format!(
            "i=0\nwhile [ ! -e {} ] && [ $i -lt 1200 ]; do sleep 0.05; i=$((i+1)); done\necho \"snap $@\" >> {}",
            gate.display(),
            log.display()
        ),
    )?;
    status(
        Command::new("sh")
            .arg(hooks.join("emergency_end"))
            .env("SEPLOS_SITE_SNAPSHOT", snap)
            .env("SEPLOS_LOADS_CONF", d.join("none"))
            .env("SEPLOS_EMERGENCY_END", "true")
            .env("SEPLOS_PAGER_DUTY", "true"),
    )?;
    assert!(!log.exists(), "the hook must not wait for it");
    std::fs::write(&gate, "")?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    // The snapshot creates the log with `>>` and then writes the line: wait for the whole line, not just the file.
    while !std::fs::read_to_string(&log).is_ok_and(|text| text.ends_with('\n'))
        && std::time::Instant::now() < end
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(
        std::fs::read_to_string(&log)?,
        "snap --wait-cameras 180 emergency_end\n"
    );
    Ok(())
}
