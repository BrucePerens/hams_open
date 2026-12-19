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

* **Battery.** Enters below 30% charge, or (trusted clock) in daylight when the battery is neither charging nor full (90% or more), but that daylight criterion cannot re-enter within an hour of an emergency ending (so a weak-sun morning cannot flap it). Leaves at 40% or more, and with a trusted clock only when also full or charging, all for ten minutes without a break. With an untrusted clock (degraded mode) only the charge counts: enters below 30%, leaves at 40% or more.
* **Starlink** (only when `NETWORK_CHANNELS` is set in `--loads-conf`, so the dish can really be cut). Enters when none of `--net-target` (default hams.com and three public resolvers, TCP 443; any one answering counts) has answered for 15 minutes (after a 10-minute dish warm-up). Emergency mode powers the dish off, so in a Starlink-only emergency, every `--starlink-test-interval` (3 h), while the battery charges in daylight (degraded clock: charge of 30% or more), the daemon leaves the emergency for a `--starlink-test-window` (15 min). If the internet answers it stays out; otherwise, after one last probe, it re-enters.

Each command runs once per transition, not on every poll. Every `--reconcile-interval` (1 h, and at start) the daemon checks `--emergency-target` (`hams-emergency.target`) with systemd: a system left in the emergency (a restart, a failed `emergency_end`) is adopted and ended once no reason holds; an emergency the system is not in (a failed start) is dropped and `emergency_end` runs so the dish is never left off. With no BMS reading for an hour the battery reason is dropped (prefer Starlink on). A hook that fails (non-zero exit, or still running after `--hook-timeout`, 120 s) is run again every minute for as long as it fails (for example while the relay board is unreachable); the history page shows it in red under the status line (`/api/fault`).

**Backstop.** An emergency that has lasted `--max-emergency-secs` (default 6 h) while the battery is at 50% or more ends (reason `max-duration`, log line `BACKSTOP`): the network is restored, the daylight criterion cannot re-enter for an hour, and the Starlink countdown starts over, so the network is cut again only if the conditions genuinely persist. A battery below 50% is never ended by it. `cargo test --release --test sim` runs the time-compressed simulator (see `HANDOVER.md`).

"Sun up" means the *useful* sun, computed from `--latitude`/`--longitude` and the system clock: solar
elevation above 15 degrees (`USEFUL_SUN_ELEVATION_DEG`; below it the panels cannot be expected to out-produce
the site load), not geometric sunrise (-0.833 degrees). On 2026-12-19 Macdoel went dark at sunrise with the
battery at 69% because the old rule fired at geometric sunrise, hours before the panels charged. Leaving an
emergency needs only a trusted clock, charging and 40% charge: charging itself proves the sun. "Charging" means pack current above `--charge-threshold` (default 0.5 A).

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

`hooks/` holds the two hook programs, the `network_power` helper (the emergency hooks call `/usr/local/sbin/hams-emergency-start|end`; `network_power on|off` switches (per `NETWORK_CUT_STATE`, see the table below) the network relay channels listed in `/etc/seplos_rs/loads.conf` with `waveshare-relay`, and does nothing with a journal warning while that is TBD), a `loads.conf` template and `seplos_rs.service` (`IgnoreOnIsolate=yes` so the emergency target does not stop it). The unit runs `ExecStopPost=-/usr/libexec/seplos_rs/network_power on`, so whenever the daemon stops, crashes, is killed or hangs (`WatchdogSec=600`; the daemon sends `WATCHDOG=1` after each finished poll-and-decide cycle) both relays are released and the network is restored, and systemd restarts it for ever (`Restart=always`, `RestartSec=5`, `StartLimitIntervalSec=0`). **Install step, hardware watchdog:** `install -D -m 0644 hooks/hardware-watchdog.conf /etc/systemd/system.conf.d/hardware-watchdog.conf` (`RuntimeWatchdogSec=30`), then reboot or `systemctl daemon-reexec`, so a hung Pi resets itself; the relay board keeps its relay state through that, and the daemon releases the relays when it starts. Cross-build: `cargo build --release --target aarch64-unknown-linux-musl` with `RUSTFLAGS=-Clinker=rust-lld`.

**Relay polarity and channels (Macdoel, `NETWORK_CUT_STATE`, default `on`).** `NETWORK_CHANNELS="15 16"`: 15 = router, 16 = Victron 48-6 (Starlink, PoE switch, cameras; its enable). Both relays are energized (ON) to cut the network and enable emergency mode, OFF for normal mode. An unpowered relay board is therefore normal mode (router, Starlink, PoE switch and cameras powered), the fail-safe.

| Mode | `network_power` | Waveshare relay (channels 15 and 16) | Network |
|---|---|---|---|
| emergency (`emergency_start`) | `off` | `waveshare-relay on 15`, `on 16` (ON) | cut, Victron enabled |
| normal (`emergency_end`, startup `ExecStartPre network_power on`) | `on` | `waveshare-relay off 15`, `off 16` (OFF) | powered |

`NETWORK_CUT_STATE=off` inverts both rows. `network_power on|off` keeps its meaning (on = network powered) for the daemon; only the relay command inverts.
