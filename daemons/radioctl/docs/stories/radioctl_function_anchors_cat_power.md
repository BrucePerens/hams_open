# radioctl function anchors, CAT power on and off (CI-V)

Anchors for the CI-V power commands (`18 00` off, `18 01` on) and the line-speed hook they need. Tests cite each anchor with `Tests [@ANCHOR: ...]`.
Transmit gate: nothing here opens the transmit gate or keys a radio. Power-off needs no gate (it ends any transmission); power-on is only bytes and a wait.

## `description.rs`

### `enum CivWakeTable` [@ANCHOR: radioctl:radioctl_core_description_civ_wake_table]

The number of `FE` bytes the model's CI-V guide prints for the power-on command, by line speed: `Standard` (IC-7610 and IC-7300MK2 guides) or `Compact` (IC-9700 guide). The count includes the two `FE` of the ordinary preamble.

### `enum CivPowerOnPort` [@ANCHOR: radioctl:radioctl_core_description_civ_power_on_port]

Which connector the guide says accepts the power-on command: `Unstated`, `RemoteJack` (only the REMOTE jack in remote standby: IC-7600, IC-7800, IC-7850/7851) or `UsbPort` (IC-7760). The USB serial port of a radio is powered by the radio, so a radio that is off may need the REMOTE jack; where the guide does not say, `Unstated`.

### `fn fe_count(self, baud: u32) -> usize` [@ANCHOR: radioctl:radioctl_core_civ_wake_table_fe_count]

The `FE` count for a line speed. A speed between rows uses the next higher row (extra `FE` bytes are harmless), a speed above the last row scales the last row's count up, and a speed of 0 (not told) uses the last row. Pure; no I/O.

## `rigfile.rs`

### `enum CivWakeTableName` [@ANCHOR: radioctl:radioctl_core_rigfile_civ_wake_table_name]

The rig file's `civ.wake_table` (`"standard"` or `"compact"`); absent means standard. A non-default value needs a `civ.wake_table` fact.

### `enum CivPowerOnPortName` [@ANCHOR: radioctl:radioctl_core_rigfile_civ_power_on_port_name]

The rig file's `civ.power_on_port` (`"unstated"`, `"remote-jack"`, `"usb-port"`); absent means unstated. A non-default value needs a `civ.power_on_port` fact.

## `engine.rs`

### `fn set_line_baud(&mut self, baud: u32)` [@ANCHOR: radioctl:radioctl_core_engine_box_set_line_baud]

Forwards the line-speed hook to the boxed engine. The transport owner tells the engine the speed once before the first command; only the CI-V engine uses it.

## `civ.rs`

### `fn power_on_frame(&self) -> Vec<u8>` [@ANCHOR: radioctl:radioctl_civ_engine_power_on_frame]

The bytes of the power-on command: the model's `FE` count for the line speed, then `to from 18 01 FD`. Read-only on the engine; sends nothing.

### `fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError>` [@ANCHOR: radioctl:radioctl_civ_engine_encode_stages]

Turns `Op::SetPowerState(true)` into one stage: the wake bytes and a boot wait (`POWER_ON_WAIT`), since a radio that is off answers nothing. Every other op returns `Ok(None)`. Error (`Unsupported`): the description lacks `power-control`.

### `fn set_line_baud(&mut self, baud: u32)` [@ANCHOR: radioctl:radioctl_civ_engine_set_line_baud]

Stores the line speed that sizes the wake run. Until told, the longest run is sent.

## `virtual_rig.rs`

### `fn feed_while_off(&mut self, bytes: &[u8]) -> Vec<u8>` [@ANCHOR: radioctl:radioctl_virtual_feed_while_off]

What a virtual radio that was powered off over CAT does with bytes: nothing, unless a CI-V radio gets `18 01` behind at least the slowest-speed `FE` run; it then powers on and answers `FB`. Simulated state only.

## `crates/radioctld/src/rigs.rs`

### `fn set_line_baud(&mut self, baud: u32)` [@ANCHOR: radioctl:radioctld_rigs_boxed_set_line_baud]

The daemon's boxed engine forwards the line-speed hook.

### `fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError>` [@ANCHOR: radioctl:radioctld_rigs_boxed_encode_stages]

The daemon's boxed engine forwards the timed-sequence hook (before this it used the default, which hid every engine's stages).

## `ps_power.rs` (Kenwood and Yaesu `PS`)

### `fn set(on: bool) -> Request` [@ANCHOR: radioctl:radioctl_ps_power_set]

`PS0;` or `PS1;` with no reply to wait for. Power-off uses it directly (no gate: it ends any transmission); power-on goes through `on_stages`.

### `fn read() -> Request` [@ANCHOR: radioctl:radioctl_ps_power_read]

`PS;`, answered `PS<n>;` as a power-state observation.

### `fn decode(text: &str) -> Option<Observation>` [@ANCHOR: radioctl:radioctl_ps_power_decode]

The power state in a `PS<n>;` answer: `1` is on; `0`, `2`, `3` (starting) and the other documented codes are not yet on; a non-`PS` text gives `None`.

### `fn on_stages(dummy_wait: Duration, ps_count: u8, ps_gap: Duration) -> Vec<Stage>` [@ANCHOR: radioctl:radioctl_ps_power_on_stages]

The wake: the dummy `;`, its wait, `PS1;` sent `ps_count` times `ps_gap` apart, then the boot wait. The caller gives the waits its family's books state. Bytes only; nothing is keyed.

## `kenwood.rs`, `kenwood_ts890.rs`, `yaesu.rs`, `yaesu_legacy.rs`

### `fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError>` [@ANCHOR: radioctl:radioctl_kenwood_engine_encode_stages]

Kenwood ASCII engine: `Op::SetPowerState(true)` is the dummy `;`, 250 ms, `PS1;` and the boot wait; every other op returns `Ok(None)`. Error (`Unsupported`): no `power-control` capability.

### `fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError>` [@ANCHOR: radioctl:radioctl_ts890_engine_encode_stages]

TS-890S engine: as the Kenwood one with a 150 ms dummy wait (the book says about 100 ms); the radio answers `PS3;` then `PS1;`.

### `fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError>` [@ANCHOR: radioctl:radioctl_yaesu_engine_encode_stages]

Yaesu newcat engine: the dummy `;`, 1.1 s (the books say after one and before two seconds), `PS1;` twice a second apart (the FTDX5000 book), then the boot wait. A second `PS1;` to a radio that is on does nothing.

### `fn encode_stages(&mut self, op: &Op) -> Result<Option<Vec<Stage>>, RigError>` [@ANCHOR: radioctl:radioctl_ylegacy_engine_encode_stages]

FT-817 and FT-818 engine: `Op::SetPowerState` is five `FF` dummy bytes (not `00`, which is LOCK ON on an awake radio), 250 ms, then opcode `0F` (on, followed by the boot wait) or `8F` (off). Error: no capability, or a block-model radio.

## `virtual_rig.rs`

### `fn ps_command(&mut self, arg: &str) -> Option<String>` [@ANCHOR: radioctl:radioctl_virtual_ps_command]

The virtual Kenwood or Yaesu `PS`: `PS;` answers the real state, `PS0;` powers a radio with the `power-control` capability off (dark, unkeyed), `PS1;` to a radio that is on does nothing. A radio that is off wakes only on `;` then `PS1;`, answering `PS1;` (the TS-890S `PS3;PS1;`).

## `crates/radioctld/src/service.rs`

### `async fn set_power_stat(&self, state: i64) -> Result<Body, i32>` [@ANCHOR: radioctl:radioctld_service_set_power_stat]

`\set_powerstat`: 0 turns the radio off, 1 or 3 on, over CAT. A rig without `power-control`, and Hamlib's standby (2), answer `ENAVAIL`; any other value `EINVAL`. Off needs no transmit gate; while a client owns the transmitter it first unkeys through the normal unkey (which clears the owner). On gets the longer `POWER_ON_TIMEOUT`, but is a no-op while a client is keyed or the radio already answers (a wake sequence would hold the rig's queue behind its waits). Does not touch the transmit gate.

### `async fn answers(&self) -> bool` [@ANCHOR: radioctl:radioctld_service_answers]

Whether the radio answers: `PS;` where it has one, else a frequency read; silence is false, not an error.

### `async fn get_power_stat(&self) -> Result<Body, i32>` [@ANCHOR: radioctl:radioctld_service_get_power_stat]

`\get_powerstat`: 0 with the link down; a rig with `power-control` is asked (`PS;`, never from the cache) and a rig that does not answer is 0; a rig that cannot read it (CI-V) answers 1 if it answers a frequency read, else 0; a rig without the capability answers 1 while the link is up.

## `radioctl-station`

### `trait CatPower` [@ANCHOR: radioctl:radioctl_station_station_cat_power]

Switching a radio on and off over CAT, for a radio with no power channel: `can_set_power` and `set_power`. Called only from `Station::power_on_cat` and `power_off_cat`, after the interlock for the action's class passed.

### `async fn power_on_cat(&self, id: &DeviceId, cat: &dyn CatPower) -> Result<(), StationError>` [@ANCHOR: radioctl:radioctl_station_station_power_on_cat]

`Station::power_on` for a radio with no power channel: the same class, the same `guard_action` call and dependency checks, then the CAT command. Errors as `power_on`, plus the rig's error as a `Driver` error.

### `async fn power_on_inner(&self, id: &DeviceId, cat: Option<&dyn CatPower>) -> Result<(), StationError>` [@ANCHOR: radioctl:radioctl_station_station_power_on_inner]

The one power-on behind `power_on` and `power_on_cat`; `cat` is used only by a radio whose power source is `AlwaysOn`.

### `async fn power_off_cat(&self, id: &DeviceId, cat: &dyn CatPower) -> Result<Vec<DeviceId>, StationError>` [@ANCHOR: radioctl:radioctl_station_station_power_off_cat]

`Station::power_off` for a radio with no power channel: never refused for the keyed state, dependents first, then the CAT command. Returns the devices powered off.

### `async fn power_off_inner(&self, id: &DeviceId, cat: Option<&dyn CatPower>) -> Result<Vec<DeviceId>, StationError>` [@ANCHOR: radioctl:radioctl_station_station_power_off_inner]

The one power-off behind `power_off` and `power_off_cat`.

### `impl CatPower for ActorLinks` [@ANCHOR: radioctl:radioctl_station_actorlink_cat_power]

CAT power through the radio's own actor: `Op::SetPowerState`, which needs no transmit gate. A radio whose rig lacks `power-control`, or that has no actor yet, cannot be switched. The power-on limit is 30 seconds (wake sequence and boot wait), the power-off limit 5.

### `fn cat(&self, radio: &DeviceId) -> Option<&dyn CatPower>` [@ANCHOR: radioctl:radioctl_station_manager_cat]

The manager's CAT switch of a radio: the link's, when the radio's rig can be switched.

### `fn set_cat_on(&self, radio: &DeviceId, on: bool)` [@ANCHOR: radioctl:radioctl_station_manager_set_cat_on]

Records what a CAT command left the radio as; it is the lifecycle's power evidence for that radio.

### `fn hold_probe<'a>(&'a self, radio: &'a DeviceId) -> ProbeHold<'a>` [@ANCHOR: radioctl:radioctl_station_manager_hold_probe]

Suspends the hand-on probe of a radio until `set_cat_on` runs: the station is waking the radio itself, so the probe must not ask it during the wake sequence. The hold ends when the returned guard is dropped (a press that is cancelled during the wake), one probe period later, so a hand power-on is noticed again.

### `struct ProbeHold` [@ANCHOR: radioctl:radioctl_station_struct_probe_hold]

The guard `RadioManager::hold_probe` returns while a CAT power command is under way. `mgr` is the radio manager and `radio` the device whose next probe was put off indefinitely; dropping the guard (also when the caller's future is cancelled) lets probing resume, as described below.

### `fn drop(&mut self)` [@ANCHOR: radioctl:radioctl_station_probehold_drop]

Ends a hand-on probe hold when the press that made it is dropped: unless a CAT result has already replaced the hold, the radio is probed again one probe period later.

### `fn can_set_power(&self, device: &DeviceId) -> bool` [@ANCHOR: radioctl:radioctl_station_actorlink_can_set_power]

Whether the radio has a running actor whose rig has the `power-control` capability. Read-only.

### `fn set_power(&self, device: &DeviceId, on: bool) -> BoxFuture<'_, Result<(), StationError>>` [@ANCHOR: radioctl:radioctl_station_actorlink_set_power]

Runs `Op::SetPowerState(on)` on the radio's actor: up to 30 seconds for on (wake and boot wait), 5 for off. Error (`Driver`): no actor, or the rig's own error with the radio's name. Needs no transmit gate and keys nothing.

### `fn answers(&self, device: &DeviceId) -> BoxFuture<'_, bool>` [@ANCHOR: radioctl:radioctl_station_actorlink_answers]

Whether the radio answers now: the power read where the rig has one, else a frequency read. Silence is `false`.

### `async fn probe_cat_off(&self, radio: &DeviceId)` [@ANCHOR: radioctl:radioctl_station_manager_probe_cat_off]

A radio commanded off over CAT is asked every 2 s whether it answers; an answer (switched on by hand) ends the commanded-off evidence, so the state follows the link and goes Ready.
