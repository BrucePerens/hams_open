// SPDX-License-Identifier: AGPL-3.0-or-later
//! Secret values and where they come from: a redacted [`Secret`], a [`SecretStore`] trait, an
//! in-memory store and a store of owner-only files (used for the radio LAN-session passwords).

use crate::error::{StationError, StationErrorKind};
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

// [@ANCHOR: radioctl_station_ha_lock]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}


// [@ANCHOR: radioctl_station_homeassistant_secret]
/// A secret value. Its `Debug` hides it and it has no `Display`; the only way to the text is
/// [`Secret::expose`], used where it must go on the wire.
pub struct Secret(String);

impl Secret {
    // [@ANCHOR: radioctl_station_ha_secret_new]
    /// Wraps a value.
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    // [@ANCHOR: radioctl_station_ha_secret_expose]
    /// The text, for the wire only.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    // [@ANCHOR: radioctl_station_ha_secret_debug]
    /// `Secret(<redacted>)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Where long-lived secrets come from: not a config file, not the environment of a log.
pub trait SecretStore: Send + Sync {
    /// The secret called `name`. The error never contains a value.
    fn secret(&self, name: &str) -> Result<Secret, StationError>;
}

// [@ANCHOR: radioctl_station_homeassistant_memory_secrets]
/// Secrets held in memory (tests, or a front end that has unlocked a vault).
#[derive(Default)]
pub struct MemorySecrets {
    values: Mutex<BTreeMap<String, String>>,
}

impl MemorySecrets {
    // [@ANCHOR: radioctl_station_ha_memsecrets_new]
    /// An empty store.
    pub fn new() -> MemorySecrets {
        MemorySecrets::default()
    }

    // [@ANCHOR: radioctl_station_ha_memsecrets_set]
    /// Stores a secret under a name.
    pub fn set(&self, name: &str, value: &str) {
        lock(&self.values).insert(name.to_string(), value.to_string());
    }
}

impl SecretStore for MemorySecrets {
    // [@ANCHOR: radioctl_station_ha_memsecrets_secret]
    /// The named secret, if stored.
    fn secret(&self, name: &str) -> Result<Secret, StationError> {
        lock(&self.values)
            .get(name)
            .map(|v| Secret::new(v.clone()))
            .ok_or_else(|| missing_secret(name))
    }
}

// [@ANCHOR: radioctl_station_homeassistant_file_secrets]
/// Secrets in files of a directory, one file per secret, readable by the owner only.
pub struct FileSecrets {
    dir: PathBuf,
}

impl FileSecrets {
    // [@ANCHOR: radioctl_station_ha_filesecrets_new]
    /// A store over `dir`. Nothing is read.
    pub fn new(dir: impl Into<PathBuf>) -> FileSecrets {
        FileSecrets { dir: dir.into() }
    }
}

impl SecretStore for FileSecrets {
    // [@ANCHOR: radioctl_station_ha_filesecrets_secret]
    /// Reads `<dir>/<name>`. The name must be plain (letters, digits, `_`, `-`, `.`, no
    /// separators); the file must be a regular file that group and others cannot read; one
    /// trailing newline is dropped; an empty file is refused.
    fn secret(&self, name: &str) -> Result<Secret, StationError> {
        let plain = !name.is_empty()
            && !name.starts_with('.')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if !plain {
            return Err(StationError::new(
                StationErrorKind::Config,
                "a secret name is letters, digits, underscore, hyphen and dot",
            ));
        }
        let path = self.dir.join(name);
        let meta = std::fs::metadata(&path).map_err(|_| missing_secret(name))?;
        if !meta.is_file() {
            return Err(missing_secret(name));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(StationError::new(
                    StationErrorKind::Config,
                    format!("the secret file for {name} can be read by others; make it mode 0600"),
                ));
            }
        }
        let text = std::fs::read_to_string(&path).map_err(|_| missing_secret(name))?;
        let value = text.strip_suffix('\n').unwrap_or(&text);
        if value.is_empty() {
            return Err(missing_secret(name));
        }
        Ok(Secret::new(value))
    }
}

// [@ANCHOR: radioctl_station_ha_missing_secret]
fn missing_secret(name: &str) -> StationError {
    StationError::new(
        StationErrorKind::Config,
        format!("no secret named {name} in the secret store"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: radioctl_station_ha_secret_new]
    // Tests [@ANCHOR: radioctl_station_ha_secret_expose]
    // Tests [@ANCHOR: radioctl_station_ha_secret_debug]
    // Tests [@ANCHOR: radioctl_station_homeassistant_secret]
    #[test]
    fn a_secret_never_shows_in_debug() {
        let s = Secret::new("hunter2-token");
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
        assert_eq!(s.expose(), "hunter2-token");
    }
}
