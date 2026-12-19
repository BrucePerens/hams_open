// SPDX-License-Identifier: AGPL-3.0-or-later
//! The systemd unit must release the network relays whenever the daemon stops, however it stops,
//! and must never give up restarting it.

type Res = Result<(), Box<dyn std::error::Error>>;

fn unit() -> std::io::Result<String> {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/hooks/seplos_rs.service"
    ))
}

/// The value of the first `key=` line in the unit (comments skipped).
fn value(unit: &str, key: &str) -> Option<String> {
    unit.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .find_map(|l| l.strip_prefix(&format!("{key}=")).map(str::to_owned))
}

// Tests [@ANCHOR: seplos_rs_unit_release_on_stop]
#[test]
fn stopping_for_any_reason_releases_the_relays() -> Res {
    let u = unit()?;
    assert_eq!(
        value(&u, "ExecStopPost").as_deref(),
        Some("-/usr/libexec/seplos_rs/network_power on"),
        "ExecStopPost runs after a stop, a crash, a watchdog kill and a failed start"
    );
    assert_eq!(value(&u, "Restart").as_deref(), Some("always"));
    assert_eq!(value(&u, "RestartSec").as_deref(), Some("5"));
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_unit_release_on_stop]
#[test]
fn a_start_that_keeps_failing_is_retried_forever() -> Res {
    // Without this systemd gives up after five starts in ten seconds and leaves the failed unit
    // (and whatever relay state it had) alone.
    assert_eq!(
        value(&unit()?, "StartLimitIntervalSec").as_deref(),
        Some("0")
    );
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_unit_release_on_stop]
#[test]
fn the_unit_waits_for_the_network_so_the_startup_release_can_reach_the_board() -> Res {
    let u = unit()?;
    assert_eq!(value(&u, "Wants").as_deref(), Some("network-online.target"));
    assert!(u
        .lines()
        .any(|l| l == "After=network.target network-online.target"));
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_unit_watchdog]
#[test]
fn a_hung_daemon_is_killed_by_the_watchdog() -> Res {
    let u = unit()?;
    let secs: u64 = value(&u, "WatchdogSec")
        .ok_or("WatchdogSec missing")?
        .parse()?;
    // A cycle can run two hooks of 120 s each plus the network checks; the watchdog must not fire
    // inside one.
    assert!(secs >= 400, "{secs}");
    assert_eq!(value(&u, "NotifyAccess").as_deref(), Some("main"));
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_unit_watchdog]
#[test]
fn the_pi_hardware_watchdog_setting_is_shipped() -> Res {
    let c = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/hooks/hardware-watchdog.conf"
    ))?;
    assert!(
        c.contains("[Manager]") && c.contains("\nRuntimeWatchdogSec=30\n"),
        "{c}"
    );
    Ok(())
}
