# Bring-up tests

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Run in order; stop at the first failure; record each value. Use a current-limited bench supply until step 8.
Thresholds are first guesses.

| # | Test | Method | Pass |
|---|---|---|---|
| 1 | Unpowered | meter | no shorts between buses, outputs, 5 V, 3V3, ground; port grounds open to board ground and to each other |
| 2 | Logic supply | 9 V, then 60 V, on each bus alone | 5 V and 3.3 V in range; no other bus rises; nothing warm |
| 3 | Power-up state | scope on every output while applying power, with and without ESP32 programmed | no output pulses |
| 4 | UVLO, OVLO | sweep one bus | on near 9.1 V, off near 8.6 V; off near 64.7 V (do this on one channel, supply permitting) |
| 5 | Enable and hold | switch on, then reset and reflash the ESP32 | outputs do not move |
| 6 | Turn-on ramp | 1500 uF at 57.6 V, normal; 10000 uF, slow | ramp about 0.2 s and 1 s, no timer trip |
| 7 | Current readings | electronic load, meter, 0 to 10 A on every channel | within 1% + 50 mA after calibration |
| 8 | Voltage readings | 9, 13.8, 48, 57 V | within 0.5% + 0.15 V |
| 9 | Current limit and latch | electronic load ramp past 15 A | limits at 12.1 to 15.4 A, latches within 5 ms, re-arms on command |
| 10 | Hot short | 60 V, short through a heavy switch, current and MOSFET voltage on the scope | power under 190 W after the first microseconds; latches; channel still works |
| 11 | Start limits | 8.5 A at 48 V and 6.5 A at 57.6 V, alone and with the capacitance in CIRCUIT section 4, case at 70 C, 20 starts spaced apart | starts every time; channel unharmed |
| 12 | Heat | all channels 10 A, one hour, enclosure closed | MOSFET cases under 70 C; copper, fuses, terminals acceptable |
| 13 | Wrong bus voltage | set a bus to 13.8 V, feed 48 V | refuses to switch on; the fuses on each bus are rated at least the bus voltage written beside them |
| 14 | Ethernet | ping, web page during full switching | no drops |
| 15 | Ports | CAN and RS-485 traffic at the same time, offset grounds between far ends | no errors |
| 16 | Ganging | three units; command each channel from each unit's address; unplug the link, then one unit; one unit with no network cable | every address controls all; last command wins; outputs unchanged on loss |
| 17 | Sensor offsets | thermocouples on the MOSFET tabs, all channels 10 A in the closed box, to steady state | case minus reading 5 K or less on every channel, or move the levels |
| 18 | Temperature levels | set low test levels; then warm one sensor with the ESP32 held in reset; then pull one sensor | each level acts; all outputs drop with no firmware; a missing sensor refuses starts on its channels (air sensor: all) |
| 19 | Start watch | normal and slow starts into loads just above each abort limit; ESP32 held in reset during a slow ramp | firmware drops the channel; with the ESP32 in reset the ramp completes |
| 20 | Pre-charge | channel 13 into 10000 uF; then into a short, left on for an hour at 60 V | settles within 3 V in about 20 s and Q1 closes without a trip; with the short, firmware aborts at 10 s; forced on, the resistor survives |
| 21 | Switch outputs | power up, reset the ESP32, pull the logic supply | open at power-up and with no supply; reset keeps the state |
