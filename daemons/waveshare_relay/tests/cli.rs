// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The `waveshare-relay` binary against the fake board: output, config file and exit status.

mod common;

use std::process::{Command, Output};

use common::{FakeBoard, Fault};
use waveshare_relay::Mode;

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_waveshare-relay"))
        .args(args)
        .output()
        .unwrap()
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn config_file(dir: &tempfile::TempDir, name: &str, body: &str) -> String {
    let path = dir.path().join(format!("{name}.conf"));
    std::fs::write(&path, body).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn status_prints_one_line_per_relay_and_json() {
    // Tests [@ANCHOR: waveshare_cli_main]
    // Tests [@ANCHOR: waveshare_cli_parse]
    // Tests [@ANCHOR: waveshare_cli_struct]
    // Tests [@ANCHOR: waveshare_cli_execute]
    // Tests [@ANCHOR: waveshare_cli_render_status]
    let fake = FakeBoard::start(Mode::Rtu, Fault::None);
    fake.set_relays(&[2, 30]);
    let port = fake.port.to_string();
    let out = run(&["--host", "127.0.0.1", "--port", &port, "status"]);
    assert_eq!(out.status.code(), Some(0));
    let lines: Vec<String> = text(&out).lines().map(String::from).collect();
    assert_eq!(lines.len(), 30);
    assert_eq!(
        (lines[0].as_str(), lines[1].as_str(), lines[29].as_str()),
        ("1 off", "2 on", "30 on")
    );
    let out = run(&["--host", "127.0.0.1", "--port", &port, "status", "2"]);
    assert_eq!(text(&out), "on");
    let out = run(&[
        "--json",
        "--host",
        "127.0.0.1",
        "--port",
        &port,
        "status",
        "3",
    ]);
    assert_eq!(text(&out), "{\"channel\":3,\"on\":false}");
    let out = run(&["--host", "127.0.0.1", "--port", &port, "--json", "status"]);
    let json = text(&out);
    assert!(
        json.starts_with("{\"relays\":[false,true,false,") && json.ends_with(",true]}"),
        "{json}"
    );
}

#[test]
fn switching_commands_use_the_config_file_and_flags_override_it() {
    // Tests [@ANCHOR: waveshare_cli_parse]
    // Tests [@ANCHOR: waveshare_cli_number]
    let fake = FakeBoard::start(Mode::Tcp, Fault::None);
    let dir = tempfile::tempdir().unwrap();
    let conf = config_file(
        &dir,
        "tcp",
        &format!(
            "# test board\nhost = 127.0.0.1\nmode = tcp\nport = {}\n",
            fake.port
        ),
    );
    for args in [
        vec!["on", "4"],
        vec!["toggle", "5"],
        vec!["flash-on", "6", "300"],
        vec!["all-toggle"],
    ] {
        let mut full = vec!["--config", conf.as_str()];
        full.extend(args.iter().copied());
        let out = run(&full);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(text(&out), "");
    }
    // 4,5,6 on, then all toggled: only 4,5,6 off.
    let r = fake.relays();
    assert!(!r[3] && !r[4] && !r[5] && r[0] && r[29]);
    assert_eq!(text(&run(&["--config", &conf, "version"])), "V2.00");
    // A flag beats the file: a wrong mode against a TCP board fails as a board error.
    let out = run(&[
        "--config",
        &conf,
        "--mode",
        "rtu",
        "--timeout-ms",
        "300",
        "status",
    ]);
    assert_eq!(out.status.code(), Some(1));
    let _ = std::fs::remove_file(conf);
}

#[test]
fn usage_errors_exit_2_before_connecting() {
    // Tests [@ANCHOR: waveshare_cli_failure_enum]
    // Tests [@ANCHOR: waveshare_cli_failure_from]
    let fake = FakeBoard::start(Mode::Rtu, Fault::None);
    let port = fake.port.to_string();
    for args in [
        vec!["status", "31"],
        vec!["on"],
        vec!["on", "0"],
        vec!["on", "1", "2"],
        vec!["flash-off", "1", "250"],
        vec!["explode"],
        vec!["--bogus", "status"],
        vec!["--mode", "udp", "status"],
        vec![],
    ] {
        let mut full = vec!["--host", "127.0.0.1", "--port", port.as_str()];
        full.extend(args.iter().copied());
        assert_eq!(run(&full).status.code(), Some(2), "{args:?}");
    }
    assert!(fake.requests().is_empty());
    assert_eq!(
        run(&["--config", "/nonexistent/waveshare.conf", "status"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(run(&["--help"]).status.code(), Some(0));
}

#[test]
fn board_errors_exit_1() {
    // Tests [@ANCHOR: waveshare_cli_failure_from]
    let fake = FakeBoard::start(Mode::Rtu, Fault::Exception(4));
    let out = run(&[
        "--host",
        "127.0.0.1",
        "--port",
        &fake.port.to_string(),
        "off",
        "1",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("server failure"));
}
