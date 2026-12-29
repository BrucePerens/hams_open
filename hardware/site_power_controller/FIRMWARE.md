# Firmware plan

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Not written. ESP-IDF; our code AGPL-3.0-or-later.

## 1. Pin map (ESP32-S3-WROOM-1-N8, no PSRAM)

| GPIO | Use | GPIO | Use |
|---|---|---|---|
| 1 | ADC1: mux A (current) | 14 | W5500 INTn |
| 2 | ADC1: mux B (voltage) | 15 | RS-485 RXD |
| 4, 5, 6, 7 | mux address S0 to S3 (both muxes) | 16 | RS-485 DE (pull-down) |
| 8, 9 | I2C SDA, SCL | 17 | expander interrupt |
| 10, 11, 12, 13 | W5500 CS, MOSI, SCLK, MISO | 18 | unit-link INT |
| 21 | W5500 RSTn | 38 | RS-485 TXD |
| 39, 40, 41, 42 | unit-link SPI SCK, MOSI, MISO, CS | 47, 48 | battery CAN TXD (pull-up), RXD |
| 43, 44 | UART0 console | 19, 20 | USB (programming) |

Avoided: strapping pins 0, 3, 45, 46; flash and PSRAM pins 26 to 37. GPIO39 to 42 are the pad JTAG pins (use USB
JTAG). Several pins pulse for about 60 us at power-up; none drives a channel enable. ADC2 is not used.

Expander 3 (TCA9539, 0x76): P00 to P14 the 13 slow-start selects (change one only while its channel is off), P15
channel 13 pre-charge, P16 switch output SW1, P17 SW2.

Expander 1 (TCA9539, 0x74): 13 enables, two LEDs, address bit 0. Expander 2 (0x75): 13 power-good, address bits 1 to 3.
The expanders' RESET pins are pulled high, not wired to the ESP32. After an ESP32 reset, **read** the output
registers first and adopt them; never write defaults over live channels.

## 2. Measurement timing

Set the mux address, wait 50 us, average 64 samples from each ADC1 input (about 3 ms per address), 16 addresses:
about 50 ms per full scan, so 10 to 20 scans a second. Protection does not depend on this: the LM5069 acts in
microseconds to milliseconds.

## 3. Calibration and accuracy (estimates, unverified)

- Every scan reads ground and the 2.5 V reference to correct ADC offset and gain.
- Each current channel is re-zeroed whenever it is off (removes INA281 offset, up to 300 uV = 75 mA, and bias
  currents). Drift 1 uV/K = 0.25 mA/K.
- One-time calibration per channel against a meter removes shunt and gain error (1% and 0.5% before).
- The ESP32-S3 datasheet gives +/-50 mV total error at the 0 to 2.9 V range after its own calibration: +/-0.25 A.
  With the reference, per-channel calibration and averaging, expect **about +/-(1% + 50 mA)** on current and
  **+/-(0.5% + 0.15 V)** on voltage. If that is not enough, an external ADC is the fix.

## 4. Switching rules

- Each bus has an expected voltage and tolerance (default +/-10%) and an optional current limit (for a converter).
  Refuse to switch on unless the measured bus voltage is inside the window; refuse if the bus sum would pass the limit.
- No channel setting is assumed: an unconfigured bus switches nothing.
- Before switching on, check the output reads near zero; an off channel with voltage or current is reported (shorted
  MOSFET or back-feed).
- Set the start level (normal unless the channel is set to slow) while off. Start one channel at a time and watch
  it as in CIRCUIT section 10, with the abort limits there.
- Enable, then expect power-good within 1 s (3 s for slow); otherwise disable and report the fault. No automatic retry unless the
  channel's setting asks for it.

- Channel 13 set to pre-charge (CIRCUIT section 13): keep the switch output open, check the output reads near zero,
  turn pre-charge on, wait until the output is within 3 V of the bus, enable the channel, turn pre-charge off, then
  close the switch output. Abort on the limits in section 13. On off: open the switch output first, then drop the
  enable and pre-charge. After an ESP32 reset, adopt the expander outputs; a pre-charge found on with the channel
  off is turned off.

## 5. Overload

Above 10 A for more than a few seconds (a setting, per channel, can be lower), switch off and report.
While the ESP32 is down the hardware limits and the fuses remain; channels keep their state.

## 6. Battery ports

The CAN and RS-485 ports run independently. Protocol, baud rate and device address are settings per port; none is
assumed. Candidate protocols to offer (details unverified unless marked): Pylontech-style CAN at 500 kbit/s (spoken by
many makers); Victron BMS-CAN at 500 kbit/s; Pylontech ASCII over RS-485; Seplos 2.0 over RS-485 at 19200 (the
open source `daemons/seplos_rs` already implements it); Modbus RTU BMSes (JBD, JK, Growatt and others, commonly 9600).
Start listen-only; transmit only what a selected protocol needs.

## 7. Ganged units

- There is **no leader**. Each unit broadcasts its state (channels, buses, settings, battery-port values) on the unit
  link a few times a second.
- **Every unit's Ethernet stays live, and any unit's address shows and controls the whole gang** (channels named
  unit.channel). A command for another unit's channel is forwarded over the link. A unit with no network cable is
  reached through any unit that has one.
- **Conflicting commands:** only the unit that owns a channel changes it. It takes commands one at a time, from its
  own Ethernet or the link, in the order they arrive; the last one wins. It applies its own rules (section 4) to each,
  and its next broadcast shows everyone the result. Settings are stored only by the owning unit.
- Battery ports are read by whichever unit they are wired to, and the values are shared on the link.
- If the link or a unit is lost, **every unit holds its outputs** and keeps its local protection and overload rule.
  The others show the missing unit as stale; it is still controllable at its own Ethernet address if cabled.
- Commands are never stored and replayed after a gap; one that cannot be delivered fails at once. Two units with one
  address: both report it and accept no commands from the link.
- A converter whose output feeds buses on several units needs its current limit split between those units' settings.

## 8. Temperature

Read all eight sensors once a second (CIRCUIT section 9 has the levels and their arithmetic). Act on whichever
applies.

- **Air sensor:** shutdown temperature, a setting (default 49 C = 120 F, allowed 30 to 75 C). At or above it, drop
  every enable and refuse to start. Warn from 6 K below it (clears 9 K below). Restart one channel at a time once it
  has read more than 6 K below the setting for 5 minutes. Write the setting and that restart level to the air
  sensor's high and low limit registers at start-up and whenever the setting changes, and read them back.

The levels below are for the seven MOSFET-area sensors.

- **Warn, 55 C:** report. Clears below 52 C.
- **Refuse to start, 62 C** on the sensor covering the channel. Clears below
  57 C. Start channels one at a time, at least 2 s apart (a guess), and read again before each.
- **Shed, 68 C:** switch off the lowest-priority channel (a setting) covered by the hottest sensor, then one more
  every 30 s while any of them is still at 68 C or more.
- **All off, 75 C:** drop every enable. This also stops the hardware trip from switching things back on.
- Shed or all-off channels come back one at a time once every MOSFET-area sensor has been below 57 C for 5 minutes.
- **Failed sensor** (no I2C answer three times running, or a reading outside -40 to 110 C): report it; refuse to start
  the channels it covers; leave channels that are on as they are, with the other sensors still in force. A failed air
  sensor means the shutdown temperature cannot be checked: report it and refuse all starts. If the whole I2C bus is dead nothing can be switched anyway: hold outputs and report.
- Trip release limit: write 60 C to each MOSFET-area sensor's low-limit register at start-up and check it by reading back.
