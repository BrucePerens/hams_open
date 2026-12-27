# radioctl function anchors, batch 47

Function anchors for the `radioctl-station` crate, part 4: the real rig-actor link in `actor_link.rs` (`ActorLinks`, the `RadioLink` implementation that spawns a rig actor, unkeys the radio and tracks the actor per radio, and `LiveKey`, the keyed-state source that follows the current actor).

Transmit safety in this batch: nothing here keys a transmitter or switches hardware on its own. The one operation that touches a radio is the unkey pass in `ActorLinks::unkey_pass`, which sends `Op::SetPtt(false)` (release the transmitter) to a freshly spawned actor before the link is reported up; it can only stop a transmission, never start one. The transmit gate of a spawned actor stays closed and is the spawner's business. `LiveKey` only reads keyed state, for the station interlock, and reports unknown whenever it cannot tell.

## `crates/radioctl-station/src/actor_link.rs`

### `fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T>` [@ANCHOR: radioctl:radioctl_station_actorlink_lock]

Private helper that locks a standard `Mutex` and ignores poisoning: if another thread panicked while holding the lock, the inner guard is taken anyway instead of panicking again. The argument `m` is borrowed; the returned guard borrows it and releases the lock when dropped. It blocks while another holder has the lock, so callers must not hold the guard across an await. It cannot fail and has no side effects of its own. Used for every access to the shared link state.

### `fn transport_up(watch: &Option<watch::Receiver<LinkStatus>>) -> bool` [@ANCHOR: radioctl:radioctl_station_actorlink_transport_up]

Says whether the transport status, when there is one, reports the link as usable. `watch` is borrowed and read only: `None` (the transport has no status of its own) counts as up, and `Some` is up only when the current value is `LinkStatus::Connected`; any other status (for example reconnecting) is down. Pure and synchronous apart from borrowing the watch value for an instant; it cannot fail, never blocks and has no side effects.

### `pub fn new(spawner: Arc<dyn RigSpawner>) -> ActorLinks` [@ANCHOR: radioctl:radioctl_station_actorlink_new]

Creates the set of links. `spawner` is an owned shared reference to the application-supplied object that opens a radio's transport and spawns its actor. The new value has no slots, no spawn counts and an empty journal, a connect lock that serialises attempts, and an unkey timeout of three seconds. Returns the `ActorLinks`; cannot fail, does no I/O and spawns nothing until the manager asks for a connection.

### `pub fn with_unkey_timeout(mut self, timeout: Duration) -> ActorLinks` [@ANCHOR: radioctl:radioctl_station_actorlink_with_unkey_timeout]

Builder step that changes how long the unkey pass may take before the connection attempt counts as failed. `self` is consumed and returned, so it is meant to be called while building, before the links are shared; `timeout` is a `Duration` passed to `execute_within` for the unkey operation. A short value fails slow radios sooner and lets the manager back off. Cannot fail, no I/O, no locking.

### `pub fn handle(&self, radio: &DeviceId) -> Option<RigHandle>` [@ANCHOR: radioctl:radioctl_station_actorlink_handle]

Returns the current rig actor of a radio, for the application's own use such as queries and the transmit gate. `radio` is borrowed. The result is a clone of the stored `RigHandle`, or `None` when no actor has been registered for that radio (no connection has succeeded yet). The handle may belong to an actor whose link is now down, since a respawn replaces the slot only on the next successful connect. Briefly takes the internal mutex; cannot fail, no I/O.

### `pub fn key_source(&self, radio: &DeviceId) -> Arc<dyn KeyedSource>` [@ANCHOR: radioctl:radioctl_station_actorlink_key_source]

Builds a keyed-state source for the station interlock that always follows the radio's current actor, so a respawn does not leave the interlock looking at a dead handle. `radio` is cloned into the returned `LiveKey`, which shares the link state through an `Arc`. A radio with no actor reports unknown. The call itself takes no lock, does no I/O and cannot fail; the lookup happens each time the source is asked for the key state.

### `pub fn spawns(&self, radio: &DeviceId) -> u32` [@ANCHOR: radioctl:radioctl_station_actorlink_spawns]

Returns how many actors have been spawned for a radio since the links were created, counted on each successful spawner call in `connect` (before the unkey pass, so an actor dropped by a failed unkey is still counted). `radio` is borrowed. Returns 0 for a radio never spawned. Briefly takes the internal mutex; cannot fail, no I/O. Mainly useful to check that two connection attempts did not create two actors.

### `pub fn journal(&self) -> Vec<String>` [@ANCHOR: radioctl:radioctl_station_actorlink_journal]

Returns a copy of what the links did, oldest first: spawns, unkey passes, refusals to respawn while the transport retries, and unkey failures. Takes no arguments besides `&self`. The journal is capped at 500 lines by `note`, so the oldest lines are dropped first. Briefly takes the internal mutex to clone the list; cannot fail, no I/O. Intended for diagnostics and tests.

### `fn note(&self, line: String)` [@ANCHOR: radioctl:radioctl_station_actorlink_note]

Appends one line to the journal. `line` is owned and stored as given. After the push, anything beyond the newest 500 lines is drained from the front, so memory stays bounded. Takes the internal mutex for the duration of the push, so it must not be called while the caller already holds that lock. Returns nothing, cannot fail, performs no I/O and does not log anywhere else.

### `fn slot_state(&self, radio: &DeviceId) -> SlotState` [@ANCHOR: radioctl:radioctl_station_actorlink_state]

Classifies the current slot of a radio: `Absent` when there is no slot; `Retrying` when the transport status says it is down and the status is `Reconnecting` (it recovers by itself); `Dead` when the transport status is down in any other way, or when the actor's own `link_up()` is false; otherwise `Up`. `radio` is borrowed. Reads under the mutex; no I/O, cannot fail. Decides in `connect` whether to respawn.

### `async fn unkey_pass(&self, radio: &DeviceId, handle: &RigHandle) -> Result<KnownState, StationError>` [@ANCHOR: radioctl:radioctl_station_actorlink_unkey_pass]

Runs on a newly spawned actor before it is reported up. If the actor's capabilities include `SetPtt`, it sends `Op::SetPtt(false)` with `execute_within` and the unkey timeout; this releases a transmitter that may have been left keyed by a dead link. A failure or timeout returns a `Driver` `StationError` naming the radio. A radio that cannot key skips the unkey and says so in the journal. It then reads frequency (VFO (variable frequency oscillator, the tuning control) A) and mode freshly and returns them in a `KnownState`; read failures are ignored and leave those fields unset. Settings are never restored. Async, talks to the radio.

### `fn name(&self) -> String` [@ANCHOR: radioctl:radioctl_station_livekey_name]

`KeyedSource` method of `LiveKey` that returns the radio's id as an owned `String`, a clone of the `DeviceId` text. The interlock uses it to say which radio a keyed-state answer belongs to. No arguments besides `&self`, cannot fail, takes no lock, does no I/O.

### `fn key_state(&self) -> BoxFuture<'_, KeyState>` [@ANCHOR: radioctl:radioctl_station_livekey_key_state]

Reports the keyed state of the radio's current actor for the station interlock. Each call looks the slot up under the mutex (the lock is released before awaiting), takes a clone of the handle and whether its transport is up, and then awaits the handle's own `key_state`. With no actor, or while the transport is down or retrying, it returns `KeyState::Unknown` rather than a guess. Async; may query the actor but does not itself switch anything. Cannot fail.

### `fn link_up(&self, radio: &DeviceId) -> BoxFuture<'_, bool>` [@ANCHOR: radioctl:radioctl_station_actorlink_link_up]

`RadioLink` method: true when the radio's slot is `Up`, meaning the actor's link is up and its transport, if it has a status, is connected. `radio` is borrowed. The state is computed immediately under the mutex and the returned future just yields that boolean, so there is no I/O and it cannot fail. A missing, dead or retrying slot all give false. The manager polls it every tick.

### `fn present(&self, _radio: &DeviceId) -> BoxFuture<'_, Option<bool>>` [@ANCHOR: radioctl:radioctl_station_actorlink_present]

`RadioLink` method for presence evidence such as hotplug or a ping. A bare actor has none, so it always resolves to `None`, meaning no opinion. `_radio` is ignored. No I/O, no locking, cannot fail. The manager then relies on `link_up` and connection attempts alone.

### `fn connect(&self, radio: &DeviceId) -> BoxFuture<'_, Result<Option<KnownState>, StationError>>` [@ANCHOR: radioctl:radioctl_station_actorlink_connect]

One connection attempt, called by the manager. It first takes the async connect lock, so two ticks never spawn two actors for one radio. If the slot is `Up` it returns `Ok(None)`. While the transport is `Retrying` on its own it journals this and returns a `Driver` error ("the transport is still reconnecting"), which makes the manager back off. Otherwise it spawns an actor through the spawner (errors pass through), counts the spawn, runs the unkey pass, and only on success stores the new slot (replacing any dead one) and returns `Ok(Some(KnownState))`. A failed unkey is journalled, the new actor is dropped, and the error returned. Async; opens the transport and talks to the radio.

