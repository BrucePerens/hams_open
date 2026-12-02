# radioctld: hosting a station (selectors follow the transmit frequency)

The `[station]` section of the daemon configuration (manual chapter 9, "Hosting a station") makes radioctld build a
`radioctl-station` `Station` and start `band_follow::follow_configured` for every served rig that has `[[band_routes]]`
in the station definition. This is item 5 of the split transmit frequency work (Hamlib issue 138): amplifiers, tuners,
antenna switches and band decoders follow `active_tx_frequency`, not the CAT frequency. Nothing here opens a transmit
gate or keys a rig.

### `fn load_definition(config: &Config, station: &StationConfig) -> Result<StationDef, String>` [@ANCHOR: radioctl:radioctld_station_load_definition]

Reads the definition file and checks it against the rest of the configuration. `config` is the whole validated
configuration; `station` is its `[station]`. Returns the parsed `StationDef`. Errors (`Err(String)`): the file cannot
be read; the definition does not parse or validate (`StationDef::from_toml`); a channel's `driver` has no
`[[station.driver]]`; a channel's `rig` is not a configured `[[rig]]`. Blocking file read, no locks, no side effects;
called by `--check` through `main::load` and again by `HostedStation::start`.

### `fn build_driver(kind: &StationDriverKind) -> Result<Arc<dyn ChannelDriver>, String>` [@ANCHOR: radioctl:radioctld_station_build_driver]

Makes the channel driver of one `[[station.driver]]`: `Virtual` is an in-memory `VirtualBank` (records, switches
nothing); `Shelly` and `Tasmota` are an `HttpRelay` for `address` (an IP literal on a private network, optional port,
default 80) with `relays` relays (1 to 32). Errors: the address is not private or not an IP literal, or the relay count
is out of range. Nothing is sent to the device.

### `struct HostedStation` [@ANCHOR: radioctl:radioctld_station_hosted]

**Purpose and location.** The station the daemon hosts and the tasks that keep its selectors on the rigs' transmit
frequency. `daemons/radioctl/crates/radioctld/src/station.rs`, a pub `struct`, held in `Daemon::station`.

| Field | Type | Meaning |
|---|---|---|
| `station` | `Arc<Station>` | The station: switchboard, keyed-state interlock, definition. Public, so an embedding program can read channel state (`station.board().known(..)`) or switch by hand through the same interlock. |
| `followers` | `Vec<JoinHandle<()>>` | One band-follower task per rig that has routes. Private; ended by `stop`. |

**Invariants, ownership and concurrency.** Owned by the `Daemon`; the followers run on the daemon's runtime, share the
`Arc<Station>` and each hold a clone of their rig's handle. Every channel of the definition has a driver; a driver name
is built once and shared by the channels naming it. The station's interlock sees every served rig, not only the one a
selector follows. **Serialized form.** None; in memory only.

### `fn start(runtime: &Handle, config: &Config, station: &StationConfig, rigs: &[(String, RigHandle)]) -> Result<HostedStation, String>` [@ANCHOR: radioctl:radioctld_station_start]

Builds the station and starts the followers. `runtime` is the daemon's runtime; `rigs` are the served rigs' names and
handles, in configuration order. Steps: `load_definition`; one driver per distinct `driver` name; a `Switchboard` with
every channel; `Station::new` with every rig as a keyed source and no readiness check. Then, for each rig whose
`band_routes_for(name)` is not empty, a task running `follow_configured`: it switches the selector once at start and
after each change of `ActiveTxFrequency` or `Ptt`, only to a way not already applied. A switch refused by the interlock
(rig keyed or key state unknown) or failed by the driver is printed on stderr (`radioctld: rig NAME: selector CH way N:
reason`) and retried on the next event; the follower never opens a gate and never keys. Errors: anything from
`load_definition`, `build_driver`, `add_channel` or `Station::new`. Not idempotent across calls (each call makes its own
station and tasks). Asynchronous: spawns tasks; returns at once.

### `fn stop(self)` [@ANCHOR: radioctl:radioctld_station_stop]

Aborts the follower tasks. Selectors stay on the way they last had, as a stopped `rotctld` leaves a rotator where it
is. Called by `Daemon::stop` before the rigs are stopped. Does not block.

### `StationConfig`, `StationDriverConfig`, `StationDriverKind` [@ANCHOR: radioctl:radioctl_d_config_station_config] [@ANCHOR: radioctl:radioctl_d_config_station_driver_config] [@ANCHOR: radioctl:radioctl_d_config_station_driver_kind]

Plain data from `[station]`, in `config.rs`, deriving Debug, Clone, PartialEq, Eq; no serde (the file's own section
structs `StationSection` and `StationDriverSection` carry `[@ANCHOR: radioctl:radioctl_d_config_station_section]` and
`[@ANCHOR: radioctl:radioctl_d_config_station_driver_section]`, `deny_unknown_fields`, tagged by `kind`).

| Type / field | Type | Meaning |
|---|---|---|
| `StationConfig.definition` | `PathBuf` | The definition file; a relative path is taken from the configuration file's directory. |
| `StationConfig.drivers` | `Vec<StationDriverConfig>` | The driver banks. |
| `StationDriverConfig.name` | `String` | Name channels give in `driver`; unique. |
| `StationDriverConfig.kind` | `StationDriverKind` | `Virtual`; `Shelly { address: String, relays: u32 }`; `Tasmota { address: String, relays: u32 }` (relays 1 to 32, checked at parse). |

### `fn station_config(section: StationSection, base_dir: &Path) -> Result<StationConfig, String>` [@ANCHOR: radioctl:radioctld_config_station_config]

Validates a `[station]` section: relay counts of 1 to 32 and unique driver names (`config: station driver "x" is used
twice`, `... relays = N is outside 1..=32`), resolves the definition path against `base_dir`. Pure; the file itself is
read later by `load_definition`.
