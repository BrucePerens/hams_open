// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `hooks/network_power` helper: `on` = network powered, `off` = network cut; the relay
//! command each maps to is set by `NETWORK_CUT_STATE` in loads.conf (default `on`).

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

type Out = (Option<i32>, Vec<String>);
type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Runs `network_power <arg>` with a fake `waveshare-relay` that logs its arguments; returns
/// (exit code, relay log lines).
fn run(conf_body: &str, arg: &str) -> Res<Out> {
    run_with(conf_body, arg, "")
}

/// Like [`run`], with `after` shell lines run by the fake relay after it logs (its last command
/// is the exit status: `[ "$2" != 16 ]` fails only channel 16).
fn run_with(conf_body: &str, arg: &str, after: &str) -> Res<Out> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("log");
    let relay = dir.path().join("waveshare-relay");
    std::fs::write(
        &relay,
        format!("#!/bin/sh\necho \"$@\" >> {}\n{after}\n", log.display()),
    )?;
    std::fs::set_permissions(&relay, std::fs::Permissions::from_mode(0o755))?;
    let conf = dir.path().join("loads.conf");
    std::fs::write(&conf, conf_body)?;
    let st = Command::new("sh")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/hooks/network_power"))
        .arg(arg)
        .env("SEPLOS_LOADS_CONF", &conf)
        .env("SEPLOS_WAVESHARE_RELAY", &relay)
        .env("SEPLOS_RELAY_RETRY_SLEEP", "0")
        .env_remove("NETWORK_CUT_STATE")
        .status()?;
    let lines = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    Ok((st.code(), lines))
}

// Tests [@ANCHOR: seplos_rs_network_cut_polarity]
#[test]
fn default_polarity_cuts_the_network_with_relay_on() -> Res<()> {
    let conf = "NETWORK_CHANNELS=\"16\"\n";
    assert_eq!(run(conf, "off")?, (Some(0), vec!["on 16".to_owned()]));
    assert_eq!(run(conf, "on")?, (Some(0), vec!["off 16".to_owned()]));
    Ok(())
}

#[test]
fn explicit_on_and_off_polarities() -> Res<()> {
    let on = "NETWORK_CHANNELS=\"15 16\"\nNETWORK_CUT_STATE=on\n";
    assert_eq!(
        run(on, "off")?,
        (Some(0), vec!["on 15".to_owned(), "on 16".to_owned()])
    );
    assert_eq!(
        run(on, "on")?,
        (Some(0), vec!["off 15".to_owned(), "off 16".to_owned()])
    );
    let off = "NETWORK_CHANNELS=\"16\"\nNETWORK_CUT_STATE=off\n";
    assert_eq!(run(off, "off")?, (Some(0), vec!["off 16".to_owned()]));
    assert_eq!(run(off, "on")?, (Some(0), vec!["on 16".to_owned()]));
    Ok(())
}

#[test]
fn bad_polarity_exits_2_and_switches_nothing() -> Res<()> {
    let conf = "NETWORK_CHANNELS=\"16\"\nNETWORK_CUT_STATE=maybe\n";
    assert_eq!(run(conf, "off")?, (Some(2), vec![]));
    Ok(())
}

#[test]
fn tbd_channels_do_nothing() -> Res<()> {
    let conf = "NETWORK_CHANNELS=\"TBD\"\n";
    assert_eq!(run(conf, "off")?, (Some(0), vec![]));
    Ok(())
}

// Tests [@ANCHOR: seplos_rs_network_cut_polarity]
#[test]
fn one_channel_failing_still_tries_every_channel_and_exits_non_zero() -> Res<()> {
    let conf = "NETWORK_CHANNELS=\"15 16\"\n";
    // Channel 15 works, channel 16 never does: 16 gets three tries and the hook fails (so the
    // daemon runs it again), after 15 was switched.
    let (code, log) = run_with(conf, "off", "[ \"$2\" != 16 ]")?;
    assert_eq!(code, Some(1));
    assert_eq!(log, ["on 15", "on 16", "on 16", "on 16"]);
    // The other way round: the first channel failing must not stop the second being switched.
    let (code, log) = run_with(conf, "on", "[ \"$2\" != 15 ]")?;
    assert_eq!(code, Some(1));
    assert_eq!(log, ["off 15", "off 15", "off 15", "off 16"]);
    Ok(())
}
