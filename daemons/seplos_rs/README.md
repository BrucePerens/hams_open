# seplos_rs

Rust monitor for SEPLOS BMS batteries (protocol 2.0, ASCII over RS-485). It is a ground-up
rewrite of [seplos_c](https://github.com/BrucePerens/seplos_c): the C status printer and its
text/HTML/JSON output are gone. In their place it polls the battery and runs a command of your
choosing when the battery enters or leaves an **emergency state**.

License: AGPL-3.0-or-later.

> **Warning.** The battery is a high-energy device and can be dangerous. This software has bugs and
> limitations and must not be your only protection. Read the warnings in the seplos_c README.

## Emergency state

* **Enters** when the clock cannot be trusted, **or** the sun is up and the battery is neither charging nor full (90% or more), **or** the state of charge is 20% or less.
* **Leaves** only when the clock is trusted, the sun is up, the battery is charging or full (90% or more), **and** the state of charge has reached 30%.

Between 20% and 30% the state does not change. Each command runs once per transition, not on every poll.

"Sun up" is computed from `--latitude`/`--longitude` and the system clock (solar elevation above
-0.833 degrees). "Charging" means pack current above `--charge-threshold` (default 0.5 A).

### Clock trust

The clock is trusted when `timedatectl` reports NTP sync; or `--rtc-backed` is given (a working battery-backed RTC)
and a trusted time is on file; or this process saw an NTP sync within `--max-free-run-days`. A clock earlier than
2026-11-01, or earlier than the last trusted time saved in `--state-file`, is never trusted.

**Restarts:** the emergency state is kept in `--emergency-file` (default `/var/lib/seplos_rs/emergency`; present = in an emergency). It is written before `emergency_start` and removed after `emergency_end`. A monitor that starts with the file present resumes the emergency and runs `emergency_end` once the exit rule holds, so restarting or stopping the service never leaves the system stuck in the emergency target. Delete the file to forget an emergency.

**Starlink down:** the monitor checks the internet every `--net-check-interval` (60 s) by fetching each `--net-url` (default `https://hams.com/`; repeat the option to add a second target) with `curl`, 10 s timeout; any one answering counts. No success for `--starlink-down-secs` (15 min) enters an emergency with the reason `starlink-down` (snow on the dish or a broken dish). hams.com being down alone would cause a false emergency: add a second `--net-url` to avoid it (open question: which cheap second target). Emergency reasons are kept as a set and the emergency ends only when none holds: a charging battery cannot end a Starlink emergency, and Starlink coming back cannot end a low-battery one. While `starlink-down` holds, the existing probe windows (`probe_start`, which powers the network) recheck the internet every `--starlink-recheck-secs` (3 h) but only while the battery charges in daylight (or the clock is untrusted); the check runs inside the window, and a success clears the reason. Ending an emergency restarts the 15-minute countdown.

**Reconcile:** every `--reconcile-interval` (1 h, and at the first reading after a start) the monitor asks `systemctl is-active --emergency-target` (`hams-emergency.target`). If the system is in the emergency but the monitor thinks all is normal, `emergency_end` runs when the exit rule holds, otherwise the emergency is adopted. The pager maintenance flag is not read separately: `emergency_end` clears it.

### Probe windows

An emergency action may power off the network (the Starlink dish). So that the Pi can still sync its clock, and so a
snow-covered dish gets a chance to melt and connect, every `--probe-interval` seconds of emergency `probe_start`
runs, and `--probe-duration` seconds later `probe_end` runs. Leaving the emergency cancels a window without
running `probe_end`; `emergency_end` must restore the network.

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

The four actions are programs you provide in one directory, `--command-dir` (default `/usr/libexec/seplos_rs`).
They are run from there by full path and are not put on `PATH`, so nobody can fire them by typing a name.

| Program | Runs | Should |
|---|---|---|
| `emergency_start` | on entering an emergency | turn off every load except the Raspberry Pi and the solar system |
| `emergency_end` | on leaving it | turn everything back on |
| `probe_start` | to open a probe window | power only the network, enough to sync the clock |
| `probe_end` | to close a probe window | power the network off again |

A hook is refused, and the reason logged, unless it is an executable regular file that group and others cannot
write, in a directory that group and others cannot write. Install them with e.g.
`install -d -m 0750 -o root -g root /usr/libexec/seplos_rs` and `install -m 0750 emergency_start /usr/libexec/seplos_rs/`;
the monitor needs to run as that owner (or root) to execute them. They receive `SEPLOS_EVENT`, `SEPLOS_REASON`,
`SEPLOS_SOC`, `SEPLOS_CURRENT`, `SEPLOS_VOLTAGE`, `SEPLOS_SUN_UP`, `SEPLOS_CHARGING` and `SEPLOS_CLOCK_TRUSTED` in the
environment (the probe hooks get `SEPLOS_EVENT` only). If the BMS cannot be read, the last known state stands and the
serial port is reopened on the next poll; no action fires for a read failure.

`cargo test` runs the protocol, telemetry decoding, sun position and state-machine tests. It has not been run
against a real battery.

### Installing on a Pi

`hooks/` holds the four hook programs (the emergency hooks call `/usr/local/sbin/hams-emergency-start|end`; the probe hooks switch the network relay channels listed in `/etc/seplos_rs/loads.conf` with `waveshare-relay`, and do nothing with a journal warning while that is TBD), a `loads.conf` template and `seplos_rs.service` (`IgnoreOnIsolate=yes` so the emergency target does not stop it). Cross-build: `cargo build --release --target aarch64-unknown-linux-musl` with `RUSTFLAGS=-Clinker=rust-lld`.
