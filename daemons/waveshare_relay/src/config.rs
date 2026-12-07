// SPDX-License-Identifier: AGPL-3.0-or-later
//! The connection settings: built-in defaults, then the config file, then command-line flags.

use crate::Mode;

/// Where the tool looks for its settings when `--config` is not given.
pub const DEFAULT_PATH: &str = "/etc/hams/waveshare-relay.conf";

/// Connection settings for one board.
// [@ANCHOR: waveshare_settings_struct]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Host name or IP address of the board; `None` until a file or flag sets it.
    pub host: Option<String>,
    /// TCP port; `None` means the default of `mode` (4196 RTU, 502 TCP).
    pub port: Option<u16>,
    /// Framing on the connection.
    pub mode: Mode,
    /// Modbus unit (device) address; the 30CH answers 1.
    pub unit: u8,
    /// Connect, read and write timeout in milliseconds.
    pub timeout_ms: u64,
}

impl Default for Settings {
    // [@ANCHOR: waveshare_settings_default]
    fn default() -> Self {
        Settings {
            host: None,
            port: None,
            mode: Mode::Rtu,
            unit: 1,
            timeout_ms: 2000,
        }
    }
}

impl Settings {
    /// The port to use: the explicit one, or the mode's default.
    // [@ANCHOR: waveshare_settings_port]
    pub fn port(&self) -> u16 {
        self.port.unwrap_or_else(|| self.mode.default_port())
    }

    /// Applies one `key`/`value` setting (from a file line or a flag). Unknown keys and bad values are errors.
    // [@ANCHOR: waveshare_settings_apply]
    pub fn apply(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "host" => self.host = Some(value.to_string()),
            "port" => self.port = Some(value.parse().map_err(|_| format!("bad port {value:?}"))?),
            "mode" => {
                self.mode = Mode::parse(value)
                    .ok_or_else(|| format!("mode must be rtu or tcp, not {value:?}"))?
            }
            "unit" => self.unit = value.parse().map_err(|_| format!("bad unit {value:?}"))?,
            "timeout_ms" => {
                self.timeout_ms = value
                    .parse()
                    .ok()
                    .filter(|ms| *ms > 0)
                    .ok_or_else(|| format!("bad timeout_ms {value:?}"))?
            }
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }

    /// Applies a config file's text: `key = value` lines, `#` comments and blank lines ignored.
    // [@ANCHOR: waveshare_settings_apply_file]
    pub fn apply_file(&mut self, text: &str) -> Result<(), String> {
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected key = value", n + 1))?;
            self.apply(key.trim(), value.trim())
                .map_err(|e| format!("line {}: {e}", n + 1))?;
        }
        Ok(())
    }
}
