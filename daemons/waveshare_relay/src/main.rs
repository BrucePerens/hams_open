// SPDX-License-Identifier: AGPL-3.0-or-later
//! `waveshare-relay`: command-line control of a Waveshare Modbus POE ETH Relay 30CH board, for shell scripts.
//!
//! Exit status: 0 success, 1 the board could not be reached or refused or garbled the request, 2 usage or config error.

use std::process::ExitCode;
use std::time::Duration;

use waveshare_relay::config::{Settings, DEFAULT_PATH};
use waveshare_relay::{Action, Flash, RelayBoard};

const USAGE: &str = "usage: waveshare-relay [--config FILE] [--host H] [--port P] [--mode rtu|tcp] [--unit U] [--timeout-ms MS] [--json] COMMAND
commands:
  status [N]           print every relay as 'N on|off' (or just 'on|off' for channel N); --json for JSON
  on N | off N | toggle N
  all-on | all-off | all-toggle
  flash-on N MS        relay N on for MS milliseconds (multiple of 100), then off
  flash-off N MS       relay N off for MS milliseconds (multiple of 100), then on
  version              board software version
channels are 1..30. Settings come from /etc/hams/waveshare-relay.conf (key = value: host, port, mode, unit, timeout_ms),
then the flags. Default mode rtu (port 4196), mode tcp uses port 502.
exit status: 0 ok, 1 board or network error, 2 usage or config error";

/// One parsed command line.
// [@ANCHOR: waveshare_cli_struct]
#[derive(Debug)]
struct Cli {
    settings: Settings,
    json: bool,
    command: Vec<String>,
}

/// Parses flags and loads the config file; flags override the file.
// [@ANCHOR: waveshare_cli_parse]
fn parse(args: &[String]) -> Result<Cli, String> {
    let mut config_path: Option<String> = None;
    let mut flags: Vec<(&str, String)> = Vec::new();
    let mut json = false;
    let mut command = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let key = match arg {
            "--config" => "config",
            "--host" => "host",
            "--port" => "port",
            "--mode" => "mode",
            "--unit" => "unit",
            "--timeout-ms" => "timeout_ms",
            "--json" => {
                json = true;
                i += 1;
                continue;
            }
            "-h" | "--help" => return Err(String::new()),
            _ if arg.starts_with("--") => return Err(format!("unknown option {arg}")),
            _ => {
                command.push(arg.to_string());
                i += 1;
                continue;
            }
        };
        let value = args
            .get(i + 1)
            .ok_or_else(|| format!("{arg} needs a value"))?
            .clone();
        if key == "config" {
            config_path = Some(value);
        } else {
            flags.push((key, value));
        }
        i += 2;
    }
    let mut settings = Settings::default();
    match &config_path {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            settings
                .apply_file(&text)
                .map_err(|e| format!("{path}: {e}"))?;
        }
        None => match std::fs::read_to_string(DEFAULT_PATH) {
            Ok(text) => settings
                .apply_file(&text)
                .map_err(|e| format!("{DEFAULT_PATH}: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{DEFAULT_PATH}: {e}")),
        },
    }
    for (key, value) in flags {
        settings.apply(key, &value)?;
    }
    if command.is_empty() {
        return Err("no command given".into());
    }
    Ok(Cli {
        settings,
        json,
        command,
    })
}

/// Parses a number argument, naming it in the error.
// [@ANCHOR: waveshare_cli_number]
fn number<T: std::str::FromStr>(what: &str, text: Option<&String>) -> Result<T, String> {
    let text = text.ok_or_else(|| format!("missing {what}"))?;
    text.parse().map_err(|_| format!("bad {what} {text:?}"))
}

/// Prints relay states as text lines or one JSON object.
// [@ANCHOR: waveshare_cli_render_status]
fn render_status(states: &[bool], only: Option<u16>, json: bool) -> String {
    let word = |on: bool| if on { "on" } else { "off" };
    match only {
        Some(ch) => {
            let on = states.get(usize::from(ch) - 1).copied().unwrap_or(false);
            if json {
                format!("{{\"channel\":{ch},\"on\":{on}}}")
            } else {
                word(on).to_string()
            }
        }
        None if json => {
            let items: Vec<String> = states.iter().map(|on| on.to_string()).collect();
            format!("{{\"relays\":[{}]}}", items.join(","))
        }
        None => states
            .iter()
            .enumerate()
            .map(|(i, on)| format!("{} {}", i + 1, word(*on)))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// What went wrong: a usage problem (exit 2) or a board problem (exit 1).
// [@ANCHOR: waveshare_cli_failure_enum]
enum Failure {
    Usage(String),
    Board(waveshare_relay::Error),
}

impl From<waveshare_relay::Error> for Failure {
    // [@ANCHOR: waveshare_cli_failure_from]
    fn from(e: waveshare_relay::Error) -> Self {
        match e {
            waveshare_relay::Error::BadChannel(_) | waveshare_relay::Error::BadInterval(_) => {
                Failure::Usage(e.to_string())
            }
            other => Failure::Board(other),
        }
    }
}

/// Runs one command against the board and returns what to print.
// [@ANCHOR: waveshare_cli_execute]
fn execute(cli: &Cli) -> Result<Option<String>, Failure> {
    let s = &cli.settings;
    let words: Vec<&str> = cli.command.iter().map(String::as_str).collect();
    let arg = |n: usize| cli.command.get(n);
    // Validate the whole command before connecting, so a typo never reaches the board.
    let channel = |n: usize| -> Result<u16, Failure> {
        let ch: u16 = number("channel", arg(n)).map_err(Failure::Usage)?;
        waveshare_relay::channel_address(ch)?;
        Ok(ch)
    };
    // [@ANCHOR: waveshare_cli_op]
    enum Op {
        Status(Option<u16>),
        Set(u16, Action),
        All(Action),
        Flash(u16, Flash, u64),
        Version,
    }
    let (op, arity) = match words.first().copied().unwrap_or("") {
        "status" if words.len() == 1 => (Op::Status(None), 1),
        "status" => (Op::Status(Some(channel(1)?)), 2),
        "on" => (Op::Set(channel(1)?, Action::On), 2),
        "off" => (Op::Set(channel(1)?, Action::Off), 2),
        "toggle" => (Op::Set(channel(1)?, Action::Toggle), 2),
        "all-on" => (Op::All(Action::On), 1),
        "all-off" => (Op::All(Action::Off), 1),
        "all-toggle" => (Op::All(Action::Toggle), 1),
        name @ ("flash-on" | "flash-off") => {
            let kind = if name == "flash-on" {
                Flash::On
            } else {
                Flash::Off
            };
            let ms: u64 = number("milliseconds", arg(2)).map_err(Failure::Usage)?;
            waveshare_relay::flash_units(ms)?;
            (Op::Flash(channel(1)?, kind, ms), 3)
        }
        "version" => (Op::Version, 1),
        other => return Err(Failure::Usage(format!("unknown command {other:?}"))),
    };
    if words.len() != arity {
        return Err(Failure::Usage(format!(
            "wrong number of arguments for {}",
            words[0]
        )));
    }
    let host = s.host.clone().ok_or_else(|| {
        Failure::Usage(format!(
            "no host: give --host or set host in {DEFAULT_PATH}"
        ))
    })?;
    let mut board = RelayBoard::connect(
        &host,
        s.port(),
        s.mode,
        s.unit,
        Duration::from_millis(s.timeout_ms),
    )?;
    Ok(match op {
        Op::Status(only) => Some(render_status(&board.status()?, only, cli.json)),
        Op::Set(ch, action) => board.set(ch, action).map(|_| None)?,
        Op::All(action) => board.set_all(action).map(|_| None)?,
        Op::Flash(ch, kind, ms) => board.flash(ch, kind, ms).map(|_| None)?,
        Op::Version => {
            let v = board.version()?;
            Some(format!("V{}.{:02}", v / 100, v % 100))
        }
    })
}

// [@ANCHOR: waveshare_cli_main]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(why) if why.is_empty() => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            eprintln!("waveshare-relay: {why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match execute(&cli) {
        Ok(Some(text)) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(Failure::Usage(why)) => {
            eprintln!("waveshare-relay: {why}");
            ExitCode::from(2)
        }
        Err(Failure::Board(e)) => {
            eprintln!("waveshare-relay: {e}");
            ExitCode::from(1)
        }
    }
}
