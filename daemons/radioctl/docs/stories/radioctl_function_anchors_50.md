# radioctl function anchors, batch 50

Function anchors for the `radioctl-station` crate, the secret stores in `secrets.rs`: the redacting `Secret` and the in-memory and file-backed secret stores the radio LAN-session passwords are read from.

## `crates/radioctl-station/src/secrets.rs`

### `pub fn new(value: impl Into<String>) -> Secret` [@ANCHOR: radioctl:radioctl_station_ha_secret_new]

Wraps a secret value. The argument `value` is anything convertible to `String` and is taken by value (moved or copied into the new `Secret`). Returns the `Secret` holding it. It cannot fail and never panics. No side effects, no locking, no I/O. The wrapper exists so the text is not printed by `Debug` and has no `Display`; use `expose` to reach the text. Calling it twice gives two independent values.

### `pub fn expose(&self) -> &str` [@ANCHOR: radioctl:radioctl_station_ha_secret_expose]

Returns the secret text, borrowed from the `Secret` for as long as the borrow lives. It is the only way to the plain text and is meant for the wire only: the HTTP bearer header in `post` and the WebSocket auth message in `session`. Argument: `&self`, read only. It cannot fail, takes no lock, does no I/O and is idempotent. Do not log or store the result.

### `fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result` [@ANCHOR: radioctl:radioctl_station_ha_secret_debug]

The `Debug` implementation of `Secret`. It always writes the fixed text `Secret(<redacted>)` to the formatter `f` (mutably borrowed, supplied by the formatting machinery) and never the value, so a secret cannot leak through `{:?}` in a log line, an error or a derived `Debug` of a struct holding it. Returns the formatter's `fmt::Result`, an error only if the underlying writer fails. No other side effects, no lock.

### `pub fn new() -> MemorySecrets` [@ANCHOR: radioctl:radioctl_station_ha_memsecrets_new]

Creates an empty in-memory secret store, the one used by tests or by a front end that has unlocked a vault and wants to hand secrets to the driver. No arguments. Returns a `MemorySecrets` with an empty map behind a `Mutex`; it is the same as `MemorySecrets::default()`. It cannot fail, does no I/O and reads nothing from disk.

### `pub fn set(&self, name: &str, value: &str)` [@ANCHOR: radioctl:radioctl_station_ha_memsecrets_set]

Stores a secret under a name in the in-memory store. Arguments: `name` and `value`, both borrowed and copied into owned strings; an existing secret with the same name is replaced. Takes `&self` because the map is behind a `Mutex`, which is locked for the insert only (a poisoned lock is recovered, see `lock`). Returns nothing, cannot fail and does no I/O. Nothing is validated, so an empty name or value is accepted here.

### `fn secret(&self, name: &str) -> Result<Secret, StationError>` [@ANCHOR: radioctl:radioctl_station_ha_memsecrets_secret]

The `SecretStore` implementation of `MemorySecrets`: looks `name` (borrowed) up in the map and returns a new `Secret` holding a copy of the value. Locks the map briefly. Error: when no secret has that name it returns `StationErrorKind::Config` from `missing_secret`, whose message names the secret but never a value. No I/O, no side effects, and repeated calls return equal results until `set` changes the entry.

### `pub fn new(dir: impl Into<PathBuf>) -> FileSecrets` [@ANCHOR: radioctl:radioctl_station_ha_filesecrets_new]

Creates a file-backed secret store over the directory `dir`, taken by value and kept as a path. Nothing is read or checked here: the directory need not exist yet, and every check happens in `secret`. Returns the `FileSecrets`. It cannot fail, takes no lock, and does no I/O, so it is safe to call on a startup path before the directory is mounted.

### `fn secret(&self, name: &str) -> Result<Secret, StationError>` [@ANCHOR: radioctl:radioctl_station_ha_filesecrets_secret]

The `SecretStore` implementation of `FileSecrets`: reads the file `<dir>/<name>`. The name must be plain: non-empty, not starting with a dot, and only ASCII letters, digits, underscore, hyphen and dot, so it cannot name a path outside the directory. The file must be a regular file; on Unix, if group or others have any permission bit (mode and 0o077 nonzero) it is refused with a message telling the owner to use mode 0600. One trailing newline is dropped and an empty result is refused. Errors, all `StationErrorKind::Config`: bad name, missing or unreadable file or directory (reported as a missing secret, with no operating system detail), a non-regular file, loose permissions, or an empty file. Side effect: one `metadata` call and one file read; no lock, and nothing is cached, so changes on disk are seen on the next call.

### `fn missing_secret(name: &str) -> StationError` [@ANCHOR: radioctl:radioctl_station_ha_missing_secret]

Builds the error returned when a secret cannot be found or is unusable: kind `StationErrorKind::Config` and the message "no secret named {name} in the secret store". Argument: `name`, borrowed, used only in the message; the secret value is never involved. Returns the `StationError`; it cannot fail, does no I/O and takes no lock. Used by both secret stores so a missing file and an empty file look alike to the caller.

### `fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T>` [@ANCHOR: radioctl:radioctl_station_ha_lock]

Locks a mutex and returns the guard, ignoring poisoning: if another thread panicked while holding the lock, the inner guard is taken anyway instead of panicking. Argument: `m`, a borrowed `Mutex<T>` of any type. It blocks until the lock is free, so callers keep the critical section short and never hold it across an `.await`. It cannot fail or panic itself. Used for the secret map, the audit log, the state cache and the expectations map.
