# seplos_rs

Rust monitor for SEPLOS BMS batteries (protocol 2.0, ASCII over RS-485). It is a ground-up
rewrite of [seplos_c](https://github.com/BrucePerens/seplos_c): the C status printer and its
text/HTML/JSON output are gone. In their place it polls the battery and runs a command of your
choosing when the battery enters or leaves an **emergency state**.

License: AGPL-3.0-or-later.

> **Warning.** The battery is a high-energy device and can be dangerous. This software has bugs and
> limitations and must not be your only protection. Read the warnings in the seplos_c README.

## Emergency state

An emergency has two reasons and ends only when neither holds (details in `HANDOVER.md`).

* **Battery.** Enters below 40% charge, or (trusted clock) when, in useful daylight and with the battery not full (below 90%), the net current has been a real discharge (below -1 A) at every poll for 30 minutes (see "Snow on the panels" below; one low reading no longer enters). Leaves at 50% or more, and with a trusted clock only when also full or charging, all for ten minutes without a break. With an untrusted clock (degraded mode) only the charge counts: enters below 40%, leaves at 50% or more.
* **Starlink** (only when `NETWORK_CHANNELS` is set in `--loads-conf`, so the dish can really be cut). Enters when none of `--net-target` (default hams.com and three public resolvers, TCP 443; any one answering counts) has answered for 15 minutes (after a 10-minute dish warm-up). Emergency mode powers the dish off, so in a Starlink-only emergency, every `--starlink-test-interval` (3 h), while the battery charges in daylight (degraded clock: charge of 40% or more), the daemon leaves the emergency for a `--starlink-test-window` (15 min). If the internet answers it stays out; otherwise, after one last probe, it re-enters.

Each command runs once per transition, not on every poll. Every `--reconcile-interval` (1 h, and at start) the daemon checks `--emergency-target` (`hams-emergency.target`) with systemd: a system left in the emergency (a restart, a failed `emergency_end`) is adopted and ended once no reason holds; an emergency the system is not in (a failed start) is dropped and `emergency_end` runs so the dish is never left off. With no BMS reading for an hour the battery reason is dropped (prefer Starlink on). A hook that fails (non-zero exit, or still running after `--hook-timeout`, 120 s) is run again every minute for as long as it fails (for example while the relay board is unreachable); the history page shows it in red under the status line (`/api/fault`).

**Backstop.** An emergency that has lasted `--max-emergency-secs` (default 6 h) while the battery is at 60% or more ends (reason `max-duration`, log line `BACKSTOP`): the network is restored, and the Starlink countdown starts over, so the network is cut again only if the conditions genuinely persist (the battery reason needs a fresh 30 minutes of discharge). It fires only when the battery is at 60% or more and the useful sun is up (trusted clock): at night a restore could not be confirmed and would only drain the battery. A battery below 60% is never ended by it.

**Snow on the panels (design goal).** The panels not carrying the load is detected by *debounced discharge*, not by one reading: in useful daylight the net battery current must be below `-1 A` (`--discharge-enter-amps`) at every 10 s poll for 30 minutes (`--daylight-confirm-secs`, 1800). A single poll that is not a discharge (a brightening cloud, a missed reading, dusk, an emergency) restarts the count, so clouds that swing the net current around zero (solar minus the ~1.7 A site load) never enter: the recorded 2026-12-19 pattern (net +1.1 to +6.7 A at 5-minute samples) never has 30 minutes below -1 A. Once entered, the emergency holds (exit needs charging) through the night; the 6 h backstop restores the network only when the battery is at 60% or more *and* the useful sun is up, so the next daylight test can confirm the same day. If the panels still do not carry the load, 30 minutes of discharge re-enter (no dwell blocks it). **The BMS reads 0.00 A below about 0.48 A**, so it barely counts the emergency draw (at most 25 W, unmeasured) and its state of charge reads high after a long emergency. Modelled (100 Ah / 52 V assumed, 90 W site load, 25 W in emergency, no sun at all): from 70% the true charge is 30% after about 3 days and the battery is empty after about 5.5 days, while the BMS still reads 55% or more; from 90%, 50% and 35% it is empty after about 7, 4 and 2.7 days. `cargo test --release --test snow` models it. `cargo test --release --test sim` runs the time-compressed simulator (see `HANDOVER.md`).

"Sun up" means the *useful* sun, computed from `--latitude`/`--longitude` and the system clock: solar
elevation above 15 degrees (`USEFUL_SUN_ELEVATION_DEG`; below it the panels cannot be expected to out-produce
the site load), not geometric sunrise (-0.833 degrees). On 2026-12-19 Macdoel went dark at sunrise with the
battery at 69% because the old rule fired at geometric sunrise, hours before the panels charged. Leaving an
emergency needs only a trusted clock, charging and 50% charge: charging itself proves the sun. "Charging" (used for the exit and the Starlink test windows, and shown to the hooks) means pack current above `--charge-threshold` (default 0.5 A); it no longer decides entry. The `-5.0` stopgap drop-in is not needed with this rule and is deleted at deploy.

### Clock trust

The clock is trusted when `timedatectl` reports NTP sync; or `--rtc-backed` is given (a working battery-backed RTC)
and a trusted time is on file; or this process saw an NTP sync within `--max-free-run-days`. A clock earlier than
2026-11-01, or earlier than the last trusted time saved in `--state-file`, is never trusted.

## Use

```
seplos_rs --device /dev/ttyUSB0 --latitude 41.83 --longitude -121.92 --rtc-backed
```

### History page

The monitor keeps a per-day summary (lowest and highest charge, amp-hours in and out, hours in emergency) and
five-minute samples for the last 48 hours in `--history-dir` (default `/var/lib/seplos_rs/history.txt`, a plain text
file). It serves a read-only page with daily, monthly and annual graphs at `--web-listen` (default
`127.0.0.1:8080`; `off` disables it). The annual view averages every recorded year by calendar month, which is where a
winter shortfall shows. The page has no login: bind it to the VPN or LAN address, never a public one. Readings are
recorded only while the clock is trusted. Days are in site-local time, taken as UTC plus the longitude's whole-hour offset
(no daylight saving).

### Hook programs

The two actions are programs you provide in one directory, `--command-dir` (default `/usr/libexec/seplos_rs`).
They are run from there by full path and are not put on `PATH`, so nobody can fire them by typing a name.

| Program | Runs | Should |
|---|---|---|
| `emergency_start` | on entering an emergency (and when a Starlink test window fails) | turn off every load except the Raspberry Pi and the solar system, including the network |
| `emergency_end` | on leaving it (and to open a Starlink test window) | turn everything back on, the network first |

A hook is refused, and the reason logged, unless it is an executable regular file that group and others cannot
write, in a directory that group and others cannot write. Install them with e.g.
`install -d -m 0750 -o root -g root /usr/libexec/seplos_rs` and `install -m 0750 emergency_start /usr/libexec/seplos_rs/`;
the monitor needs to run as that owner (or root) to execute them. They receive `SEPLOS_EVENT`, `SEPLOS_REASON`,
`SEPLOS_SOC`, `SEPLOS_CURRENT`, `SEPLOS_VOLTAGE`, `SEPLOS_SUN_UP`, `SEPLOS_CHARGING` and `SEPLOS_CLOCK_TRUSTED` in the
environment (`SEPLOS_REASON` is `battery`, `starlink-down`, joined by `+`, or `recovered`, `test` or `reconcile` for ends; the BMS values are absent when it did not answer). If the BMS cannot be read the port is reopened on the next poll; no action fires for a read failure alone.

`cargo test` runs the protocol, telemetry decoding, sun position and state-machine tests. It has not been run
against a real battery.

### Installing on a Pi

`hooks/` holds the two hook programs, the `dish_heater` helper (see "Starlink dish snow-melt heater" below), the `network_power` helper (the emergency hooks call `/usr/local/sbin/hams-emergency-start|end`; `network_power on|off` switches (per `NETWORK_CUT_STATE`, see the table below) the network relay channels listed in `/etc/seplos_rs/loads.conf` with `waveshare-relay`, and does nothing with a journal warning while that is TBD), a `loads.conf` template and `seplos_rs.service` (`IgnoreOnIsolate=yes` so the emergency target does not stop it). The unit runs `ExecStopPost=-/usr/libexec/seplos_rs/network_power on`, so whenever the daemon stops, crashes, is killed or hangs (`WatchdogSec=600`; the daemon sends `WATCHDOG=1` after each finished poll-and-decide cycle) both relays are released and the network is restored, and systemd restarts it for ever (`Restart=always`, `RestartSec=5`, `StartLimitIntervalSec=0`). **Install step, hardware watchdog:** `install -D -m 0644 hooks/hardware-watchdog.conf /etc/systemd/system.conf.d/hardware-watchdog.conf` (`RuntimeWatchdogSec=30`), then reboot or `systemctl daemon-reexec`, so a hung Pi resets itself; the relay board keeps its relay state through that, and the daemon releases the relays when it starts. Cross-build: `cargo build --release --target aarch64-unknown-linux-musl` with `RUSTFLAGS=-Clinker=rust-lld`.

**Relay polarity and channels (Macdoel, `NETWORK_CUT_STATE`, default `on`).** `NETWORK_CHANNELS="15 16"`: 15 = router, 16 = Victron 48-6 (Starlink, PoE switch, cameras; its enable). Both relays are energized (ON) to cut the network and enable emergency mode, OFF for normal mode. An unpowered relay board is therefore normal mode (router, Starlink, PoE switch and cameras powered), the fail-safe.

| Mode | `network_power` | Waveshare relay (channels 15 and 16) | Network |
|---|---|---|---|
| emergency (`emergency_start`) | `off` | `waveshare-relay on 15`, `on 16` (ON) | cut, Victron enabled |
| normal (`emergency_end`, startup `ExecStartPre network_power on`) | `on` | `waveshare-relay off 15`, `off 16` (OFF) | powered |

`NETWORK_CUT_STATE=off` inverts both rows. `network_power on|off` keeps its meaning (on = network powered) for the daemon; only the relay command inverts.

## Starlink dish snow-melt heater (optional)

Off by default. With `DISH_HEATER_POLICY="on"` in `/etc/seplos_rs/loads.conf` (read at start) the daemon manages the dish's snow-melt heater mode through the `dish_heater` hook, which needs the `starlink-dish` CLI (`daemons/starlink_dish`) installed and the dish reachable at 192.168.100.1:9200. The dish normally stays `ALWAYS_OFF`; the daemon sets `AUTO` while the battery can pay for it and back to `ALWAYS_OFF` when it cannot:

* `AUTO` at `DISH_HEATER_ON_SOC` (60%) or more, or at `DISH_HEATER_ON_CHARGING_SOC` (50%) or more while charging with the useful sun up on a trusted clock; `ALWAYS_OFF` below `DISH_HEATER_OFF_SOC` (45%); in between nothing changes, so it cannot flap.
* **Snow possible?** There is no weather source and the dish reports no usable snow or heating signal, so the rule is the battery alone. `AUTO` lets the dish itself decide when to heat: it heats only when it senses snow or ice on its face, so allowing it costs nothing on a clear day.
* **Stale charge.** After more than 24 hours of emergency since the battery was last full, the reading is not believed: the heater stays `ALWAYS_OFF` until the battery reads 90% or more while charging (a daemon restart forgets this).
* In an emergency the dish is power-cut by the existing hooks; the heater policy makes no dish call then (or in a Starlink test window), and waits two minutes after it ends for the dish to boot.
* The dish is called only when the wished mode differs from the last applied one, at most one change per 10 minutes; a failed call is logged and retried after 1, 2, 4, 8, then every 10 minutes. Calls run on a worker thread with the hook timeout, so they never delay polling or the emergency hooks. The first call after a daemon start brings the dish in line with the wish (a write at each start while the policy is on).
* History: every mode change or failure, a dish power sample (`power_w` from `starlink-dish status`) one minute after each change and every five minutes while `AUTO`, and the length of each finished `AUTO` period are kept as `H` lines in the history file and logged to the journal, so the first real heating event measures its power.

Tests: `src/heater.rs` (unit), `tests/dish_heater_hook.rs` (the hook against a fake CLI), and `tests/sim.rs` (the simulator drives the policy with a dish whose set calls can fail; a 50 000-seed no-flap run).
### Camera snapshots (`site_snapshot`)

`site_snapshot <reason>` photographs the four Reolink cameras at Macdoel, within a 60 s budget: the roof PTZ at presets `Starlink antenna` and `Solar panels` (found by name, moved with `ToPos`, then a wait for the move and focus), and one frame each from the south, north and indoor cameras. At night (sun down at the site) the roof IR illuminator is set to Auto for the shots (`night_light=led` uses the white LED instead) and put back afterwards; the roof camera is always returned to preset `Road` (its resting position; `home_preset` in `cameras.env`); the indoor camera is not moved. Pictures go to `/var/lib/seplos_rs/snaps/YYYY/MM/DD/<utc>-<reason>-<camera>.jpg` with a 1280-pixel copy `...-small.jpg` for the status report, and one JSON line per run is appended to `snaps/index.jsonl` (cameras, files, errors, lighting used). Rotation keeps 14 days and 2 GB, oldest first. Hooks: `emergency_start` runs it first (bounded to 75 s, failures ignored); `emergency_end` (also the Starlink test window) runs `site_snapshot --wait-cameras 180 emergency_end` in the background. By hand: `site_snapshot manual`; `site_snapshot --test-lighting` takes the antenna shot with no light, IR auto, IR auto with black and white forced, and the white LED, for comparing at night (pictures `...-test-lighting-roof_starlink_<light>.jpg`).

Settings and the camera login are in `/etc/seplos_rs/cameras.env` (template `hooks/cameras.env`). It needs the `curl` program (the cameras use a self-signed HTTPS certificate).

Install: `install -m 0755 site_snapshot /usr/local/bin/`; `install -d -m 0755 /etc/seplos_rs`; `install -m 0600 -o root cameras.env /etc/seplos_rs/` and put the password in; re-install the hooks `emergency_start` and `emergency_end` into `/usr/libexec/seplos_rs/`. Without `site_snapshot` installed the hooks skip the step.

`cameras.env` keys: `user`, `password` (required), `scheme` (`https`), `roof`, `south`, `north`, `indoor` (hosts or `off`), `latitude`, `longitude`, `keep_days` (14), `keep_gb` (2), `night_light` (`ir`, `led`, `none`), `night` (`yes`/`no` overrides the sun), `home_preset` (`Road`), `budget`, `move_wait`, `focus_wait` (seconds). Index line fields: `utc`, `reason`, `night`, `light` (lighting used; `+failed` if it did not take), `shots` (each `camera`, `file`, `small`, `bytes`, `error`), `notes` (for example a light or the roof position that could not be restored). Command line: `reason`, `--config`, `--dir`, `--wait-cameras SECONDS`, `--test-lighting`.
## Status reports to hams.com

Every 5 minutes, and at once when an emergency starts or ends, `seplos_rs` writes one JSON report (battery %, current, voltage, emergency and its reason, whether the clock is trusted, the states of relay channels 15 and 16 from `waveshare-relay status --json`, a dish summary from `starlink-dish status`, and "emergency entered/left" events) into `--status-spool` (default `/var/lib/hams-local-relay/status-spool`). The site's `hams_local_relay` queues those files and sends them to hams.com over its own uplink, in order, with the original times, and drops each only when hams.com acknowledges it; `seplos_rs` has no key and no connection of its own. Nothing is written while the directory does not exist, and the two tools are optional (a missing or failing one just leaves its key out). Give the `seplos_rs` user write access to the spool (the relay creates it group-writable). The format and the three parts are in hams_com `docs/proposals/RELAY_STATUS_UPLINK.md` and `docs/runbooks/RELAY_STATUS_API.md`.

### Status report types (`src/status_report.rs`)

- `Event` [@ANCHOR: seplos_rs_status_event_struct]: one event line of a report. `level` is `info` or `warning`; `text` says what happened (at most 500 characters are sent).
- `Snapshot` [@ANCHOR: seplos_rs_status_snapshot_struct]: the battery and controller state in a report. `battery` is state of charge %, current A (negative discharging) and voltage V, absent while the BMS does not answer; `emergency` is true in an emergency or test window; `reason` is `battery`, `starlink-down` or both joined by `+` (empty when not in an emergency); `clock_trusted` is whether the system clock can be believed; `uptime_s` is seconds since the program started; `last_error` is the last BMS read failure, empty when the last read worked.
- `Extras` [@ANCHOR: seplos_rs_status_extras_struct]: facts from optional tools. `relay_15` and `relay_16` are the on/off state of those Waveshare channels; `dish` is the dish tool's one-line summary; each is `None` when the tool is absent or fails, and its key is then left out of the report.
- `Schedule` [@ANCHOR: seplos_rs_status_schedule_struct]: when a report is due. `last` is when the previous report was made; `was_emergency` is the emergency state at the previous poll (`None` before the first), so a change can be reported as an event.

## Data structures

Every type of the daemon, with each field. Types are plain data; none can fail on construction unless its entry says so.

### `Evidence` ([@ANCHOR: seplos_rs_type_evidence])

**Purpose.** The inputs of the clock-trust decision, gathered once per poll and passed by value to `trusted`. Defined in `src/clock.rs`.

| Field | Type | Meaning |
|---|---|---|
| `now_unix` | u64 | Wall clock, seconds since the Unix epoch. |
| `ntp_synchronized` | bool | Whether `timedatectl` reports NTP synchronisation. |
| `last_trusted_unix` | Option<u64> | Wall time saved the last time the clock was trusted; `None` if never. |
| `secs_since_ntp_in_process` | Option<u64> | Monotonic seconds since this process last saw an NTP sync; `None` if it has not. |
| `rtc_backed` | bool | The operator asserts a working battery-backed RTC (`--rtc-backed`). |
| `max_free_run_secs` | u64 | How long a past NTP sync is believed (`--max-free-run-days` in seconds). |

**Special concerns.** It is `Copy`, has no behaviour and cannot fail; every combination is a valid input. A clock before the build floor or behind `last_trusted_unix` is never trusted whatever the other fields say.

### `Config` ([@ANCHOR: seplos_rs_type_config])

**Purpose.** The timing parameters of the emergency controller, all in seconds except `starlink_enabled`; `Default` gives the production values. Defined in `src/emergency.rs`.

| Field | Type | Meaning |
|---|---|---|
| `starlink_down_secs` | u64 | No successful internet check for this long is a Starlink failure (900). |
| `starlink_enabled` | bool | Whether the Starlink reason exists at all, true only when the network relay is configured so the dish can be cut. |
| `test_interval` | u64 | Seconds between test windows while the Starlink reason holds (10800). |
| `test_window` | u64 | Length of one test window (900). |
| `reconcile_interval` | u64 | Seconds between checks of the real system against the controller state (3600). |
| `net_check_interval` | u64 | Seconds between internet checks while the network is up (60). |
| `blind_secs` | u64 | With no battery reading for this long the battery reason is dropped (3600). |
| `charge_dwell` | u64 | After an emergency ends, the daylight-not-charging criterion cannot enter for this long (3600). |
| `exit_hold` | u64 | The exit condition must hold this long unbroken before a battery emergency ends (600). |
| `warmup_secs` | u64 | A freshly powered dish needs this long before it can answer; it is not counted as down (600). |
| `hook_retry_secs` | u64 | Seconds before a hook that reported failure is run again (60). |

**Special concerns.** No field is validated; zero values make the corresponding timer fire on every poll. The simulator in `tests/sim.rs` builds its own values.

### `Reading` ([@ANCHOR: seplos_rs_type_reading])

**Purpose.** What the controller knows of the battery and the sky at one instant, passed to `Controller::step`. Defined in `src/emergency.rs`.

| Field | Type | Meaning |
|---|---|---|
| `soc` | f32 | State of charge, percent. |
| `charging` | bool | Pack current is above the configured charge threshold. |
| `clock_trusted` | bool | The system clock can be trusted. |
| `sun_up` | bool | The sun is up at the installation; meaningless when the clock is untrusted. |

**Special concerns.** The daylight rules look at `sun_up` only when `clock_trusted` is true; with an untrusted clock only `soc` counts.

### `Hook` ([@ANCHOR: seplos_rs_type_hook])

**Purpose.** An action the caller of the controller must perform: run a hook program, carrying the reason text. Defined in `src/emergency.rs`.

| Field | Type | Meaning |
|---|---|---|
| `Start(String)` | variant | Run `emergency_start`; the string is passed as `SEPLOS_REASON`. |
| `End(String)` | variant | Run `emergency_end`; the string is passed as `SEPLOS_REASON`. |

**Special concerns.** The controller never runs a program itself; a hook that fails is returned again after `hook_retry_secs`.

### `Mode` ([@ANCHOR: seplos_rs_type_mode])

**Purpose.** Where the controller is: normal operation, an emergency, or a Starlink test window. Defined in `src/emergency.rs`.

| Field | Type | Meaning |
|---|---|---|
| `Normal` | variant | Everything on. |
| `Emergency` | variant | Loads and the dish off. |
| `Testing { started }` | variant | A Starlink test window opened at `started` (monotonic seconds, `u64`); the emergency is left for its duration. |

**Special concerns.** Only `Controller` changes the mode; a failed reconcile can move it from Emergency to Normal.

### `Controller` ([@ANCHOR: seplos_rs_type_controller])

**Purpose.** The emergency state machine. It is a pure function of the readings and times it is fed and of the injected `World`, so the simulator can drive it with compressed time. Defined in `src/emergency.rs`.

| Field | Type | Meaning |
|---|---|---|
| `cfg` | Config | Timing parameters. |
| `mode` | Mode | Current mode. |
| `battery` | bool | The battery reason holds. |
| `starlink` | bool | The Starlink reason holds. |
| `link` | Link | Internet reachability countdown. |
| `last_net` | Option<u64> | Time of the last internet check. |
| `last_test` | u64 | Time the last test window opened. |
| `last_reconcile` | Option<u64> | Time of the last reconcile. |
| `last_reading` | Option<(u64, Reading)> | Latest battery reading and when it came. |
| `last_exit` | Option<u64> | When the last emergency ended, for the dwell rule. |
| `clear_since` | Option<u64> | Since when the battery exit condition has held unbroken. |
| `(further private fields)` |  | Hook retry and warm-up bookkeeping; see `emergency.rs`. |

**Special concerns.** Fields are private; use `Controller::new`, `step` and `reason_text`. It cannot fail: an unknown system state (`None` from the World) leaves the controller unchanged.

### `Date` ([@ANCHOR: seplos_rs_type_date])

**Purpose.** A calendar date, proleptic Gregorian, ordered and printed as `YYYY-MM-DD`. Defined in `src/history.rs`.

| Field | Type | Meaning |
|---|---|---|
| `year` | i32 | Year, e.g. 2026. |
| `month` | u8 | Month 1-12. |
| `day` | u8 | Day of month 1-31. |

**Special concerns.** `parse` rejects a month or day out of range but does not check month lengths.

### `Day` ([@ANCHOR: seplos_rs_type_day])

**Purpose.** One site-local day summary, the unit of the stored daily history. Defined in `src/history.rs`.

| Field | Type | Meaning |
|---|---|---|
| `date` | Date | The site-local date. |
| `min_soc` | f32 | Lowest state of charge seen, percent. |
| `max_soc` | f32 | Highest state of charge seen, percent. |
| `ah_in` | f32 | Amp-hours into the battery. |
| `ah_out` | f32 | Amp-hours out of the battery. |
| `emergency_secs` | u32 | Seconds spent in an emergency. |
| `samples` | u32 | Polls recorded. |

**Special concerns.** A gap longer than 600 s between polls is not counted as time at the last current.

### `Sample` ([@ANCHOR: seplos_rs_type_sample])

**Purpose.** One recent poll, kept in a bounded queue for the history page graph. Defined in `src/history.rs`.

| Field | Type | Meaning |
|---|---|---|
| `unix` | u64 | Unix time. |
| `soc` | f32 | State of charge, percent. |
| `current` | f32 | Amps, positive when charging. |
| `voltage` | f32 | Pack voltage. |
| `emergency` | bool | In an emergency at that time. |

**Special concerns.** Old samples are dropped as new ones arrive.

### `Status` ([@ANCHOR: seplos_rs_type_status])

**Purpose.** The latest reading, shown at the top of the history page. Defined in `src/history.rs`.

| Field | Type | Meaning |
|---|---|---|
| `unix` | u64 | Unix time of the reading. |
| `sample` | Sample | The reading. |
| `clock_trusted` | bool | Whether the clock was trusted. |

**Special concerns.** Replaced on every poll; not persisted.

### `Period` ([@ANCHOR: seplos_rs_type_period])

**Purpose.** A summary over several days, for the monthly, annual and seasonal views. Defined in `src/history.rs`.

| Field | Type | Meaning |
|---|---|---|
| `label` | String | `YYYY-MM`, `YYYY`, or `MM` for the seasonal profile. |
| `days` | u32 | Days that contributed. |
| `min_soc` | f32 | Lowest charge on any contributing day. |
| `avg_min_soc` | f32 | Mean of the daily minimum charge. |
| `avg_ah_in` | f32 | Mean amp-hours in per day. |
| `avg_ah_out` | f32 | Mean amp-hours out per day. |
| `emergency_hours` | f32 | Total hours in emergency. |

**Special concerns.** Built on demand from `Day` records; never stored.

### `History` ([@ANCHOR: seplos_rs_type_history])

**Purpose.** All stored history: the daily summaries, the recent samples and the latest status, for one site. Defined in `src/history.rs`.

| Field | Type | Meaning |
|---|---|---|
| `days` | Vec<Day> | Daily summaries, oldest first. |
| `recent` | VecDeque<Sample> | Recent samples. |
| `last_unix` | Option<u64> | Time of the last recorded poll. |
| `utc_offset_secs` | i64 | Site local time minus UTC, to find the local date. |
| `status` | Option<Status> | Latest reading. |

**Special concerns.** Fields are private; `History::new(utc_offset_secs)` makes an empty one. It is saved and loaded as text under `--history-dir`.

### `Link` ([@ANCHOR: seplos_rs_type_link])

**Purpose.** When the internet (hams.com) last answered, and how long without an answer counts as down. Defined in `src/link.rs`.

| Field | Type | Meaning |
|---|---|---|
| `last_ok` | u64 | Monotonic time of the last successful check. |
| `down_after` | u64 | Seconds without success after which the link is down. |

**Special concerns.** Times are monotonic seconds. `new` believes the link up at the time given.

### `Args` ([@ANCHOR: seplos_rs_type_args])

**Purpose.** The command-line arguments of the daemon, parsed by clap; `--help` prints each one. Defined in `src/main.rs`.

| Field | Type | Meaning |
|---|---|---|
| `device` | String | Serial device on the BMS RS-485 port (default /dev/ttyUSB0). |
| `baud` | u32 | Serial speed (19200). |
| `address` | u8 | BMS address 0-15 (0). |
| `pack` | u8 | Battery pack number (1). |
| `latitude` | f64 | Site latitude, north positive; required. |
| `longitude` | f64 | Site longitude, east positive; required. |
| `charge_threshold` | f32 | Amps above which the battery counts as charging (0.5). |
| `interval` | u64 | Seconds between polls (10). |
| `command_dir` | String | Directory of the hook programs, run by full path only (/usr/libexec/seplos_rs). |
| `rtc_backed` | bool | The installation has a battery-backed RTC. |
| `max_free_run_days` | u64 | Days a past NTP sync is believed (7). |
| `web_listen` | String | Address and port of the history page, or `off` (127.0.0.1:8080). |
| `history_dir` | String | Directory of the battery history (/var/lib/seplos_rs). |
| `state_file` | String | File holding the last trusted time. |
| `net_target` | Vec<String> | host:port internet probes; repeatable. |
| `(timing options)` |  | `net_check_interval`, `starlink_down_secs`, `starlink_test_interval`, `starlink_test_window`, `reconcile_interval`, `hook_timeout`, `loads_conf` and `emergency_target`: see the README Use section and `--help`. |

**Special concerns.** A missing required argument or an unparsable value makes clap print the error and exit with status 2 before anything else runs.

### `RealWorld` ([@ANCHOR: seplos_rs_type_real_world])

**Purpose.** The production `World`: it answers the controller by probing the internet and asking systemd. Defined in `src/main.rs`.

| Field | Type | Meaning |
|---|---|---|
| `targets` | &[String] | The host:port probes tried by `net_ok`; any one answering counts. |
| `target` | &str | The systemd emergency target name asked by `system_in_emergency`. |

**Special concerns.** `net_ok` makes TCP connects with a timeout and so can block the poll loop for a few seconds; `system_in_emergency` returns `None` when systemctl cannot say.

### `ProtocolError` ([@ANCHOR: seplos_rs_type_protocol_error])

**Purpose.** Why a SEPLOS frame could not be exchanged or understood; returned by every protocol and telemetry function. Defined in `src/protocol.rs`.

| Field | Type | Meaning |
|---|---|---|
| `Io(std::io::Error)` | variant | The serial port failed or timed out. |
| `BadStart` | variant | The reply did not begin with `~`. |
| `NotHex` | variant | A non-hex character where hex was required. |
| `UnsupportedVersion(u8)` | variant | The major protocol version is not 2. |
| `BadLengthChecksum` | variant | The 4-bit checksum in the LENGTH field is wrong. |
| `BadChecksum` | variant | The frame checksum is wrong. |
| `Response(u8)` | variant | The BMS returned a non-zero response code. |
| `Truncated` | variant | The INFO field is too short for what was asked. |

**Special concerns.** None is retried inside the protocol layer; the poll loop logs the error and tries again at the next interval.

### `Telemetry` ([@ANCHOR: seplos_rs_type_telemetry])

**Purpose.** The battery values the emergency logic needs, decoded from a `TELEMETRY_GET` reply. Defined in `src/telemetry.rs`.

| Field | Type | Meaning |
|---|---|---|
| `current_amps` | f32 | Pack current, positive while charging. |
| `voltage` | f32 | Total pack voltage in volts. |
| `state_of_charge` | f32 | 0.0 to 100.0 percent. |

**Special concerns.** Decoding fails with `ProtocolError::Truncated` if the reply is short; the values are not range-checked.

### `Reader` ([@ANCHOR: seplos_rs_type_reader])

**Purpose.** A cursor over the ASCII-hex INFO field, used to decode the reply in order. Defined in `src/telemetry.rs`.

| Field | Type | Meaning |
|---|---|---|
| `data` | &[u8] | The INFO bytes. |
| `pos` | usize | Offset of the next byte to take. |

**Special concerns.** Private. `take` fails with `Truncated` instead of reading past the end.

### `Response` ([@ANCHOR: seplos_rs_type_response])

**Purpose.** An HTTP response before it is written to the connection. Defined in `src/web.rs`.

| Field | Type | Meaning |
|---|---|---|
| `status` | u16 | HTTP status code (200, 400, 404 or 405). |
| `content_type` | &'static str | `Content-Type` value. |
| `body` | String | Body text; not sent for HEAD. |

**Special concerns.** The page is read-only and has no login; `serve` answers 503 beyond 32 concurrent connections.

### `DishMode` [@ANCHOR: seplos_rs_struct_dish_mode]

`src/heater.rs`. The two Starlink snow-melt modes this policy uses: `Off` disables the dish heater (`ALWAYS_OFF`), and `Auto` lets the dish decide when to heat (`AUTO`). The forced-on mode is never used, so the battery cannot be drained by a heater left on.

### `HeaterConfig` [@ANCHOR: seplos_rs_struct_heater_config]

`src/heater.rs`. The dish heater policy's settings. `enabled` turns it on (off: no dish call is ever made); `on_soc`, `on_charging_soc` and `off_soc` are state-of-charge percentages for switching to `AUTO` and back; `min_change_secs` limits mode changes; `dish_boot_secs` delays calls after an emergency; `status_secs` spaces power samples.

### `Action` [@ANCHOR: seplos_rs_struct_heater_action]

`src/heater.rs`. What the heater policy asks its caller to do, off the battery poll loop: `Set` the dish snow-melt mode, or read the dish `Status` to log its power. The caller reports the result with `set_done` or `status_done`, and no further action is returned until it does.

### `Heater` [@ANCHOR: seplos_rs_struct_heater]

`src/heater.rs`. The heater policy's state. `cfg` settings; `want` and `applied` the wished and last applied mode; `next_try` and `fails` retry pacing; `quiet_until` the pause after an emergency; `in_flight` an action awaiting its report; `auto_since` when heating began; `next_status` the next power sample; `last_tick` the last call; `uncounted_secs` emergency time since the battery last read full while charging.

### `HeaterEvent` [@ANCHOR: seplos_rs_struct_heater_event]

`src/history.rs`. One dish heater event written to the history. `unix` is the time; `what` is `set-auto`, `set-off`, their `-failed` forms, `status` or `period`; `soc` the state of charge in percent; `power_w` the dish power in watts when known; and `secs`, for `period`, how long the heater was allowed.

### `Done` [@ANCHOR: seplos_rs_struct_heater_done]

`src/main.rs`. What the dish worker thread sends back to the poll loop: `Set` with the mode asked for and whether the `dish_heater` hook succeeded, or `Status` with the dish power in watts, or none when the hook failed or its output did not parse.
