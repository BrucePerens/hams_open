# Site power controller

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

A general-purpose board that switches and measures DC loads at a remote site. Licence: AGPL-3.0-or-later.
**Design on paper only: nothing has been bought, built, wired, powered or measured.**

- [CIRCUIT.md](CIRCUIT.md): channel, supply and port circuits, with the sums.
- [FIRMWARE.md](FIRMWARE.md): pin map, measurement, accuracy, ports, ganging (no firmware is written yet).
- [PARTS.md](PARTS.md): parts list.
- [BRINGUP.md](BRINGUP.md): tests and pass criteria.

## What it does

- 13 switched channels, 10 A each: four on each of three supply buses (A, B, C) plus one "converter feed" channel.
- The three buses are identical and voltage-independent, any voltage about 9 to 60 V. The expected voltage of each
  bus is a setting; firmware refuses to switch on a channel whose measured bus voltage does not match.
- Hardware current limit, power limit and fault latch per channel, independent of firmware.
- Current on every channel, voltage on every output and bus.
- ESP32-S3 with wired Ethernet. It does all the analog measurement.
- Two separate battery/equipment ports, usable at the same time: one CAN, one RS-485, each isolated.
- Several units can be ganged under common control over a third, dedicated isolated CAN link. Every unit's Ethernet
  stays live and any unit's address shows and controls the whole gang; there is no leader.

A DC-DC converter is optional and external: wire its input to a channel output and its output to a bus, and set that
bus's current limit to what the converter can give. (Example: an isolated 48 V, 6 A unit with 32 to 70 V input, such
as the Victron Orion-Tr 48/48-6A; figures unverified, its datasheet could not be fetched.)

## Block diagram

```
 bus A --fuse/TVS--+--[CH1..CH4]------------------> OUT1..4
 bus B --fuse/TVS--+--[CH5..CH8, CH13 feed]-------> OUT5..8, OUT13
 bus C --fuse/TVS--+--[CH9..CH12]-----------------> OUT9..12
 (common negative) |
                   |   each CHn: fuse - 4 mohm shunt - MOSFET      (LM5069 limits; INA281 measures)
                   |        current (13) --> mux A (16:1) --> ADC1
                   |        voltages (16) -> mux B (16:1) --> ADC1
                   |        enables, power-good <--> I2C expanders
                   |
                   +--diode-OR--> LM5164 5 V --> 3.3 V LDO --> ESP32-S3-WROOM-1
                                       |                        |-- SPI --> W5500 --> Ethernet jack
                                       |                        |-- TWAI --> isolated CAN ------> battery CAN
                                       |                        |-- UART --> isolated RS-485 ---> battery RS-485
                                       |                        +-- SPI --> MCP2518FD --> isolated CAN --> unit link (2 jacks)
                                       +-- three isolated 5 V converters for the three ports
```

## Choices made here (all reversible)

| Subject | Choice | Why |
|---|---|---|
| Shunt | 4 mohm (not 5) | LM5069 minimum limit is 48.5 mV: 5 mohm would limit at 9.7 A, below the 10 A rating |
| One shunt per channel | shared by LM5069 and INA281 | less loss and copper; the bias currents (tens of uA) are negligible |
| Hot-swap controller | LM5069-1 (latch off) | LM5066I needs at least 10 V (we need 9 V), costs more, and its PMBus telemetry duplicates the ADC |
| MOSFET | CSD19536KTT, 100 V | safe operating area; TI uses it in the LM5069 design example |
| Turn-on | gate capacitor sets about 340 V/s | capacitive inrush stays below the limits, so the fault timer can be short |
| Expander | TCA9539 | no internal pull-ups, powers up as inputs, keeps outputs while the ESP32 resets |
| Ports | CAN and RS-485 separate, each isolated | they work at the same time; battery negative may differ from board ground |

## Verified and not verified

Read in the maker's datasheet (2026-12-27): LM5069 thresholds, equations and ratings; CSD19536KTT ratings and safe
operating area (read by eye from the graph, so about 20% uncertainty); INA281 errors and ratings; LM5164 reference,
on-time equation and limits; ESP32-S3 strapping pins, start-up glitches and ADC error; CD74HC4067 on-resistance and
leakage; TCA9539 without pull-ups; ISO1042 and ISO1410 bus ratings; MCP2518FD supply and SPI speed; LM5066I range.

**Not verified:** every price and stock level (none looked up); the passive, connector, fuse, TVS, isolated
converter, LDO and magnetics-jack part numbers; the converter datasheet; BMS protocol details other than as marked;
ADC noise and linearity on this board; thermal performance; the diode-OR and buck ripple network; surge behaviour.

## Open questions

1. **Large resistive loads at higher voltage will not start.** With 75 W power limit, a plain resistive load starts
   only if V x V / (4 R) is below about 55 W: 10 A at 13.8 V, about 4.6 A at 48 V, 3.8 A at 60 V. Electronics that
   stay off until their input is high are limited the same way (CIRCUIT section 4). Is that acceptable, or should the
   board use a larger-safe-area or second MOSFET and a higher power limit?
2. Largest load capacitance: the design allows 1500 uF per channel. Enough?
3. Which bus feeds channel 13? Drawn as bus B, fixed on the board.
4. Reverse-polarity protection on the bus inputs: none drawn (it would add a MOSFET or diode per bus).
5. Per-channel fuse: 15 A with a 58 V or higher DC rating; which family fits the board?
6. Total current per bus (40 A, 50 A with the feed): terminals and copper to match, or a lower stated bus limit?
7. Is a supply with a grounded positive ever needed? This design assumes all bus negatives are common.
8. Unit link: eight or sixteen units is enough? Drawn: sixteen.
