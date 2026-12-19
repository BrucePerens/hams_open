# seplos_rs handover (2026-12-07)

## What this is

A Rust rewrite of `BrucePerens/seplos_c`, for the Raspberry Pi that goes to Macdoel, California next week. That Pi is a
bulk relay for a receiver serving up to 200 users, powered from a solar system. `seplos_rs` talks to the SEPLOS BMS
(protocol 2.0, ASCII over RS-485), decides whether the battery is in an **emergency**, and runs hook programs when that
changes. The old C status printer and its text/HTML/JSON output were dropped on purpose. The C repo is untouched.

License: AGPL-3.0-or-later (SPDX header on every source file). Code is in `daemons/seplos_rs/`; `README.md` there is the
user documentation.

## Rules as built

* **Battery reason.** Enters below 30% charge (any clock). With a trusted clock it also enters in daylight when the battery is neither charging nor full (>= 90%), but that daylight criterion cannot enter within `charge_dwell` (1 h) of the last emergency end: in an emergency the loads are off, so a weak-sun morning (60%, 0.6 A) would exit, the loads would return, the current would go negative and it would re-enter within minutes, with the dish never warming up. It ends at 40% charge or more, and with a trusted clock only when also full (>= 90%) or charging (charging proves the sun; no elevation needed), all holding without a break for `exit_hold` (10 min). With an untrusted clock (degraded mode) the sun is unknowable, so only the charge counts (in below 30%, out at 40% or more; an untrusted clock is no longer an emergency by itself).
* **Starlink reason.** Exists only when the network relay is configured (`NETWORK_CHANNELS` in `--loads-conf`, default `/etc/seplos_rs/loads.conf`, is set and not `TBD`); otherwise the dish cannot be cut, the emergency would only stop the relay, and the daemon logs once that the reason is off. Then: no successful internet check for 15 minutes (`--starlink-down-secs`). Checks run every `--net-check-interval` (60 s) while the network is up: a TCP connect to any of `--net-target host:port` (default `hams.com:443`, `1.1.1.1:443`, `8.8.8.8:443`, `9.9.9.9:443`; any one answering is up, so hams.com being down alone cannot cause an emergency). A freshly powered dish needs 10 minutes (`warmup_secs`) before it counts: the 15-minute countdown starts after that, also after a daemon restart and after an `emergency_end`. Emergency mode powers the dish off (`hooks/emergency_start` calls `network_power off`), so only a **test window** can clear this reason: in a **Starlink-only** emergency (never while the battery reason holds), every `--starlink-test-interval` (3 h, counted from the last time the emergency began) while charging in daylight (degraded clock: charge >= 30%), `emergency_end` runs (network on, normal mode) for `--starlink-test-window` (15 min). If the internet answers the daemon stays out; at the window's end it probes once more and, only if that fails too, `emergency_start` runs again. A charge of 20% or less during a window cuts it short.
* The emergency ends only when **no** reason holds: a charging battery cannot end a Starlink emergency, and Starlink coming back cannot end a battery one.
* **Reconcile.** Every `--reconcile-interval` (1 h, and at the first tick after a start) the daemon asks `systemctl is-active --emergency-target` (`hams-emergency.target`; exit 0 active, 3 inactive, anything else is "cannot tell"). A system in the emergency that the daemon thinks normal (restart, failed hook) is adopted: it ends at once if no reason holds, otherwise `emergency_start` runs again (a restart switched the dish on). An emergency the daemon believes in but the system is not in (a failed start), or one that cannot be checked, is dropped and `emergency_end` runs so a half-done start can never leave the dish off. No state file is kept for this: the target is the truth.
* **Hooks that fail.** `run_hook` reports success or failure (non-zero exit, could not run, or killed after `--hook-timeout`, default 120 s, through the child handle) and the controller runs a failed hook again after 60 s while it still applies. `emergency_start` cuts the network only if `hams-emergency-start` succeeded; `network_power` tries each relay channel three times and exits non-zero if one still fails, and `emergency_end` always runs all its steps, exiting non-zero if the network or the end failed. `seplos_rs.service` runs `network_power on` before the daemon starts (prefer Starlink on), and an emergency still in force cuts the dish again on adoption. Residual risk: a relay that is permanently dead is retried once a minute forever.
* **Cannot decide, prefer Starlink on.** No BMS reading for an hour drops the battery reason.
* "Charging" = pack current above `--charge-threshold` (default 0.5 A). "Sun up" = the *useful* sun: solar elevation above 10 degrees (`sun::USEFUL_SUN_ELEVATION_DEG`; used for the daylight-not-charging entry and the Starlink test window gate; incident 2026-12-19: geometric sunrise (-0.833) cut Macdoel at 69% charge before the panels produced; at 41.8 N in December 10 degrees is reached ~2 h after sunrise and lost ~2 h before sunset), from `--latitude`/`--longitude` and the clock.
* **Clock trust** (`src/clock.rs`): NTP-synchronised, or `--rtc-backed` with a trusted time on file, or an NTP sync seen
  by this process within `--max-free-run-days` (default 7). A clock before 2026-11-01 or earlier than the last saved
  trusted time (`--state-file`) is never trusted.

* **Hooks** (`--command-dir`, default `/usr/libexec/seplos_rs`): `emergency_start` (pager maintenance, `hams-emergency-start`, then `network_power off`: the Starlink dish is powered off through the Waveshare relay channels in `/etc/seplos_rs/loads.conf`) and `emergency_end` (`network_power on` first, then `hams-emergency-end`, then end the pager window). `hams-emergency-start` itself only isolates `hams-emergency.target` (it keeps NetworkManager) and applies power saving; it does not cut the dish, so the relay is what makes the Starlink test meaningful. The template `loads.conf` sets `NETWORK_CHANNELS="15 16"` (Macdoel); if it is blank or TBD `network_power` does nothing, the dish stays on in an emergency, and the Starlink reason is off (nothing to test). Run by full path from that directory only, never from PATH. Refused unless an executable regular file not writable by group/other, in a directory likewise.
**Relay polarity and channels (Macdoel, `NETWORK_CUT_STATE`, default `on`).** `NETWORK_CHANNELS="15 16"`: 15 = router, 16 = Victron 48-6 (Starlink, PoE switch, cameras; its enable). Both relays are energized (ON) to cut the network and enable emergency mode, OFF for normal mode. An unpowered relay board is therefore normal mode (router, Starlink, PoE switch and cameras powered), the fail-safe.

| Mode | `network_power` | Waveshare relay (channels 15 and 16) | Network |
|---|---|---|---|
| emergency (`emergency_start`) | `off` | `waveshare-relay on 15`, `on 16` (ON) | cut, Victron enabled |
| normal (`emergency_end`, startup `ExecStartPre network_power on`) | `on` | `waveshare-relay off 15`, `off 16` (OFF) | powered |

`NETWORK_CUT_STATE=off` inverts both rows. `network_power on|off` keeps its meaning (on = network powered) for the daemon; only the relay command inverts.

* **Simulator** (`tests/sim.rs`): virtual clock, scripted battery/sun/clock/internet/BMS, fake hooks (that can fail), a dish with 10 minutes warm-up, restarts at arbitrary times. Named scenarios plus a seeded soak of 5000 random scenarios (about 3 s in release; `SOAK_SEEDS=50000` takes about 20 s and passed) assert: never stuck in the emergency target while everything is fine, every start is justified by the specification, windows end, failed hooks are corrected within the reconcile interval, no Starlink-only start sooner than 14 minutes after a restart or an emergency end, full battery never starts a battery emergency, blind BMS drops the battery reason. `cargo test --release --test sim`; `SEED=n cargo test --release --test sim debug_seed -- --ignored --nocapture` prints one scenario.
* **History page** (`src/history.rs`, `src/web.rs`, `src/index.html`): per-day summaries kept ~20 years plus 48 h of
  5-minute samples, in `--history-dir/history.txt`. Read-only web server, default `127.0.0.1:8080` (`--web-listen off`
  disables). No login: bind to VPN/LAN only. Daily, monthly and annual graphs; the annual view averages by calendar
  month to show winter shortfall. Recorded only while the clock is trusted. Days are UTC plus the longitude's
  whole-hour offset, no daylight saving.
* A failed BMS read changes no state and fires nothing; the serial port is reopened next poll.

## Status

39 unit tests pass, clippy clean (`cargo test`, `cargo clippy --all-targets`). The history page was rendered with
generated data. **Nothing has run against a real battery, a real Pi, a real RTC or Starlink.** The two C bugs I noticed
were not ported: the reply read offset in `bms.c`, and the sign handling of the two's-complement current (here a plain
`i16`). Current is assumed positive while charging, as in the C code; check that on the real battery.

## Not done (needs the user or the Pi)

1. **Pi setup.** Not started. Needs: SSH access to the Pi, how to reach the dev box and the Turris router, the Turris's
   public endpoint (static IP or DDNS), a VPN subnet. Plan: the Pi dials out to the Turris with `PersistentKeepalive`
   (it will be behind unknown NAT at Macdoel), tunnel for management only (SSH, updates), never user traffic; generate
   keys and test while the Pi is on the LAN; SSH over WireGuard only; a watchdog for the tunnel. systemd unit for
   `seplos_rs` (start at boot, restart on failure, run as the hook directory's owner or root, absolute hook path).
   `fake-hwclock` should be removed. I could not reach any machine from this session.
2. **Hook programs and Starlink power control.** Ask how loads are switched (relay, smart plug, GPIO).
3. **RTC.** User will fit a battery. Unknown which SSD/fan card is on the Pi and whether it has an RTC. Pi 5: `vcgencmd
   pmic_read_adc BATT_V` should show the RTC battery (unverified); DS3231: oscillator-stop flag, `hwclock -r` errors.
4. **BMS clock cross-check.** Agreed, not built. The BMS keeps time (`TIME_GET` 0x4D, `TIME_SET` 0x4E) and should
   survive a Pi power loss, so Pi-vs-BMS agreement within about two minutes could confirm the Pi clock. The SEPLOS manual
   (`seplos_c/seplos_manuals/SEPLOS_BMS_Communication_Protocol_V2.0.pdf`) lists the commands but its extracted text gives
   no data format, so read the real battery or find the format elsewhere first. Treat `--rtc-backed` as a claim to
   verify (readable RTC, no oscillator failure, battery voltage OK).
5. **Pager duty in Rust.** `hams_open/pager_duty` is a Python Odoo module with Python daemons. I found no Rust version
   in this repo. The user thinks one is installed on the server **prove1**, which I could not reach (no network access
   from the session; `~/.secrets` is said to have access but the chat was not linked to the user's computer). Find it
   on prove1 (`systemctl list-units --all | grep -i pager`, `ls /usr/local/bin /opt | grep -i pager`) or write a small
   Rust alerter for the Pi (watch the monitor, the relay, disk; email/push).
6. Add the new crate to `FILES` / `LICENSING.md` if the repo's conventions require it (not checked).

## Running

```
cargo build --release
./target/release/seplos_rs --device /dev/ttyUSB0 --latitude 41.83 --longitude -121.92 --rtc-backed
```

Defaults: address 0, pack 1, 19200 baud, poll every 10 s. The C defaults for address and pack were 0 and 1.
