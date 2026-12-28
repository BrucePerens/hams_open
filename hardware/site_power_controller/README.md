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
- Eight temperature sensors, with shedding by firmware and a firmware-independent over-temperature trip.
  Default shutdown at 120 F (49 C) enclosure air, configurable.
- ESP32-S3 with wired Ethernet. It does all the analog measurement.
- Two separate battery/equipment ports, usable at the same time: one CAN, one RS-485, each isolated.
- Several units can be ganged under common control over a third, dedicated isolated CAN link. Every unit's Ethernet
  stays live and any unit's address shows and controls the whole gang; there is no leader.

A DC-DC converter is optional and external: wire its input to a channel output and its output to a bus, and set that
bus's current limit to what the converter can give. (Example: an isolated 48 V, 6 A unit with 32 to 70 V input, such
as the Victron Orion-Tr 48/48-6A: input 32 to 70 V, shuts down at 28 V and restarts at 30 V, 6 A output at 40 C
(8 A for 10 s), 320 W at 25 C, 280 W at 40 C, 89% efficient, under 80 mA no-load. At full output it draws about
7.5 A from 48 V but 11 A from 32 V, over the channel's 10 A rating.)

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
| MOSFET | CSD19536KTT, 100 V, 175 C | about 52 USD per unit cheaper than a linear FET; less resistive start current above 13.8 V is accepted |
| Power limit, timer | RPWR 69.8k, CT 47 nF | safe operating area (CIRCUIT section 4) |
| Start levels | normal, or slow for capacitive loads | CIRCUIT section 10 |
| Turn-on | gate capacitor sets about 340 V/s | capacitive inrush stays below the limits, so the fault timer can be short |
| Expander | TCA9539 | no internal pull-ups, powers up as inputs, keeps outputs while the ESP32 resets |
| Ports | CAN and RS-485 separate, each isolated | they work at the same time; battery negative may differ from board ground |

## MOSFET options

The design uses the CSD19536KTT. IPB017N10N5LF is the documented alternative where 10 A resistive must start.
This table shows what each choice gives up. No MOSFET here has been bought or tested. SOA values are read by eye from 25 C graphs (about 15%, more for
PSMN4R8), derated to a **70 C case**: x 0.64 for 150 C parts, x 0.70 for 175 C parts.

Columns: price is each at about 13 pieces (@1 = only the single-piece price was seen), 2026-12-28; "start" is the
largest resistive load that starts with a 1.3 margin on DC SOA at Vds = V/2; "short" is the margin in a hot short at
60 V with that row's RPWR and CT; "cap" is the largest load capacitance that starts at the slowest power limit and
fastest ramp, from a numerical model (no load current besides the row's resistive load); "heat" is per channel at
10 A with hot Rds(on) about 1.7 x the 25 C maximum.

| MOSFET | USD, stock | Start 13.8 / 48 / 57.6 V | RPWR, CT | Short | Cap | Rds(on) max, heat | Footprint |
|---|---|---|---|---|---|---|---|
| IPB017N10N5LF, linear (alternative) | 7.90 @1, Newark 2926 | 10 / 10 / 10 A | 121k, 0.1 uF | 1.33 | 2200 uF | 1.7 mohm, 0.29 W | D2PAK-7 |
| IPB020N10N5LF, linear | 8.30 @1, DigiKey | 10 / 10 / 10 A | 121k, 0.1 uF | 1.33 | 2200 uF | 2.0 mohm, 0.34 W | D2PAK |
| IPB021N10NM5LF2, linear, 175 C | 8.38 @1, DigiKey | 10 / 10 / 10 A | 121k, 0.1 uF | 1.35 | 2200 uF | 2.1 mohm, 0.36 W | D2PAK |
| IPB033N10N5LF, smaller linear | 5.66 @1, aggregator | 10 / 7.7 / 6.4 A | 69k, 0.1 uF | 1.30 | 1000 uF | 3.3 mohm, 0.56 W | D2PAK |
| CSD19536KTT (design) | 3.91, DigiKey 11239 | 10 / 8.5 / 6.5 A | 69.8k, 47 nF | 1.4 | see CIRCUIT 4 | 2.4 mohm, 0.36 W at 100 C | D2PAK |
| PSMN8R9-100BSE, hot-swap trench | 9.03 @1, Newark 596 (2.80, none in stock, TME) | 10 / 8.3 / 6.2 A | 66k, 0.1 uF | 1.7 | 1000 uF | 10 mohm, 1.7 W | D2PAK |
| PSMN3R7-100BSE, hot-swap trench | 3.71, DigiKey 16702 | 10 / 7.0 / 5.3 A | 55k, 0.1 uF | 2.4 | 680 uF | 3.95 mohm, 0.73 W at 100 C | D2PAK |
| PSMN4R8-100BSE, hot-swap trench | 3.47, Newark 15034 | 10 / 5.0 / 3.9 A | 41k, 0.1 uF | 2.1 | 680 uF | 4.8 mohm, 0.82 W | D2PAK |
| CSD19535KTT, ordinary trench | 3.10, DigiKey (stock reports conflict) | 10 / 4.7 / 3.7 A | 37k, 22 nF | 1.7 | 470 uF | 3.4 mohm, 0.58 W | D2PAK |

Also read and dropped: CSD19532KTT (about 1.7 A at 57.6 V) and PSMN7R6-100BSE (about 4 A), neither priced.
All rows carry 10 A continuous once on. The case limit of 70 C is the same for every row; a 60 C limit would add
about 12 to 15% to the start currents of the non-LF2 rows below 10 A.

### Ways to relax the requirement

| Change | Effect |
|---|---|
| Require 6.5 A resistive at 57.6 V (8.5 A at 48 V) | the original CSD19536KTT is enough (RPWR 69k, CT 47 nF) |
| Require 10 A only at 48 V and below | CSD19536KTT reaches 8.6 A, not 10 A; still needs a linear FET |
| Faster ramp: 57.6 V in under 10 ms (gate capacitor about 1.5 nF), CT 15 nF, RPWR 121k | the start is a pulse, not DC: CSD19536KTT starts 10 A at 57.6 V (margin about 1.7, hot short about 1.4), but load capacitance drops to about 68 uF at the worst corner (150 uF at the slow corner), too little for much real equipment. Untested idea |
| Slower ramp (lower dv/dt) | no help: a resistive load's peak (V x V / 4R) is unchanged and it becomes more nearly DC |
| Lower power limit | cannot start a load whose peak exceeds the limit |
| Longer timer | raises the SOA needed; no help |
| Precharge resistor | charges capacitance only; a resistive load holds the output down |
| Two cheap MOSFETs on one gate | no: in linear operation they do not share, so only one counts |
| Two LM5069 channels in parallel, each with its own shunt and MOSFET | each limits itself, so they do share; costs a second controller, shunt and FET, more than one linear FET |

**Decided:** the CSD19536KTT, with the lower resistive start current at 48 V and above. If a site ever has to start
a 10 A resistor, fit IPB017N10N5LF (RPWR 121k, CT 0.1 uF) or IPB021N10NM5LF2.

## Cost drivers

One unit with the CSD19536KTT: **412 USD** of parts. With PSMN3R7-100BSE: **410 USD**, since the MOSFET line falls
only by 2.60 USD (and the rated start at 57.6 V falls from 6.5 A to 5.3 A). Line totals from PARTS.md:

| Item | Qty | USD | Share | Possibly cheaper |
|---|---|---|---|---|
| 80 V ATO fuse, 15 A | 13 | 100.36 | 24% | MINI Optifuse ANM80, 66.69 (1000 A rating unconfirmed, few in stock); FKS about 53 at 500 pieces |
| MOSFET: CSD19536KTT (PSMN3R7: 48.23, 12%) | 13 | 50.83 | 12% | no |
| LM5069 | 13 | 38.48 | 9% | no |
| PDS5100 output Schottky | 13 | 35.49 | 9% | a commodity 100 V 5 A part (SS510 class), price not looked up; check its surge rating |
| 80 V ATO holder 178.6165 | 13 | 33.41 | 8% | 178.6164 (80 V), 2.11 each at RS, about 27 |
| Screw terminals (estimate) | 20 | 24.00 | 6% | not priced from a distributor yet |
| INA281A2 | 13 | 20.41 | 5% | no: needs a 65 V or higher common-mode range |
| ISO1042 | 2 | 9.08 | 2% | |
| 4 mohm shunt | 13 | 6.89 | 2% | |
| Bus terminals | 6 | 6.78 | 2% | |

The five fuse, MOSFET, controller, diode and holder lines are 63% of the total.

## MOSFET temperature and resistance data

From TI SLPS540C (revised May 2025) and Nexperia's PSMN3R7-100BSE product data sheet (3 September 2018), both
downloaded from the maker on 2026-12-28. Graph values are read by eye.

| | CSD19536KTT | PSMN3R7-100BSE |
|---|---|---|
| Tj range | -55 to 175 C | -55 to 175 C |
| RthJC (junction to tab) | 0.4 K/W max | 0.3 typ, 0.37 max |
| RthJA | 62 K/W max | 50 K/W typ (minimum footprint) |
| Rds(on) at 25 C, 10 V, typ / max | 2.0 / 2.4 mohm | 3.36 / 3.95 mohm |
| Multiplier at 100 / 150 / 175 C | 1.5 / 1.9 / 2.12 (typical curve) | 1.85 / 2.4 / 2.7 (max: 7.3 at 100 C, 10.7 at 175 C) |
| Max Rds(on) at 100 / 150 / 175 C | 3.6 / 4.6 / 5.1 mohm (max x curve) | 7.3 / 9.5 / 10.7 mohm |
| **Heat at 10 A** at 100 / 150 / 175 C | **0.36 / 0.46 / 0.51 W** | **0.73 / 0.95 / 1.07 W** |
| Continuous current, tab at 25 / 100 / 150 C | 200 (package) / 192 / about 110 A | 120 (package) / 120 / about 80 A |
| SOA temperature derating | none given: SOA at 25 C only. Here linear to zero at 175 C, as TI's LM5069 datasheet does | none given: SOA at 25 C and a linear power derating to zero at 175 C. Here linear likewise |

Linear derating of a safe-area graph is an approximation: a trench MOSFET in linear operation can do worse hot.
At a 70 C tab the junction is under 1 K above it at 10 A, so either part runs far inside its ratings once on; the
limits that matter are at switch-on. With PSMN3R7 the 13 channels would make about 5 W more heat than with the
CSD19536KTT.

## Fuses

**Voltage.** Ordinary ATO and MINI blade fuses are 32 V: not usable here. Littelfuse MINI 58V (0997xxx.WXN) is rated
58 V DC, 1000 A. A 16-cell LiFePO4 pack at 3.65 V per cell is **58.4 V, above that rating**. A system that charges
to 57.0 or 57.6 V stays under it by 1.0 or 0.4 V, which leaves nothing for charger tolerance or a transient, so
**58 V is not enough** unless every source is held below 58 V in all faults. The board itself allows 64.7 V.

**What exists above 58 V** in blade form is 80 V (no 70 V plug-in blade was found; 70 V appears in bolt-down types,
not checked):

| Fuse | Size | DC rating | Price |
|---|---|---|---|
| Littelfuse FKS ATO 80V, 166.7000 series | ATO | 80 V, 1000 A (datasheet) | 15 A: 7.72 USD, Newark, 46 in stock. Distributors report it is being discontinued |
| Multicomp Pro ATP 80V blade | ATO (19 mm) | 80 V, 1000 A (datasheet) | not found |
| Optifuse ANM80 | MINI | 80 V (listing); 1000 A not confirmed | 15 A: 5.13 USD, RS, 5 in stock |

Holder: Littelfuse **178.6165.0001**, through-hole ATO holder rated 80 V (datasheet), about 2.57 USD (Octopart) or
3.38 GBP (RS). Body about 20 x 6 mm, 21.6 mm tall with pins; allow 8 mm pitch. Its datasheet states no current
rating; confirm it for 15 A. Use this holder and an 80 V fuse for the per-channel fuse F1.

### Optional per-channel output fuse

A second footprint between the MOSFET and each output terminal, same 80 V ATO holder: about 2.1 square cm of board
per holder, 21 square cm for 13; holder 2.57 and fuse 7.72 USD per channel if fitted. When not fitted, a heavy wire
link must bridge the pads.

It is in the same current path as F1, so it is useful only **sized below F1 to protect a particular load's wiring**,
and replaceable at the output:

| Continuous load | Output fuse (run at 70% of rating or less) |
|---|---|
| up to 3.5 A | 5 A |
| up to 5 A | 7.5 A |
| up to 7 A | 10 A |
| up to 10 A | 15 A (same as F1: adds nothing; fit the link) |

On a short the LM5069 acts first (breaker about 1 us, latch within 5 ms; the fuse needs longer), so the output fuse
opens only on a sustained overload under the 12 to 15 A limit, or if the MOSFET has failed shorted. Its 1000 A
interrupting rating does not replace the source-side bus fuse or breaker on a battery that can deliver more.

## Verified and not verified

Read in the maker's datasheet (2026-12-27 and 28): LM5069 thresholds, equations and ratings; IPB017N10N5LF and
CSD19536KTT safe operating area and 175 C junction rating (graphs read by eye); IPB033N10N5LF safe operating area; INA281 errors and
ratings; LM5164 reference, on-time equation and limits; ESP32-S3 strapping pins, start-up glitches and ADC error;
CD74HC4067 on-resistance and leakage; TCA9539 without pull-ups; ISO1042 and ISO1410 bus ratings; MCP2518FD supply,
crystal and SPI speed; LM5066I range; Orion-Tr 48/48-6A figures; SRR1260-470M inductor (47 uH, 2.5 A saturation);
MF-MSMF010 (60 V); fuses and holders in Fuses.

Prices: most parts looked up on 2026-12-28 (PARTS.md); the rest are estimates.

**Not verified:** the SMDJ60A clamp voltage; the shunt and output Schottky datasheets (distributor listings
only); the connectors and terminals; load regulation of the
B0505S-class isolated converters at light load (unregulated, check against the 5.5 V transceiver limit); BMS
protocols (only the 19200 baud RS-485 default is taken from the repo's seplos_rs, nothing about CAN); ADC noise and
linearity on this board; thermal performance; the diode-OR and buck ripple network; surge behaviour.

## Open questions

1. A resistive load above the rated start current is not refused by the hardware (CIRCUIT section 4). Acceptable?
2. Largest load capacitance: 1500 uF with a normal start, 10000 uF with a slow one. Enough?
3. Which bus feeds channel 13? Drawn as bus B, fixed on the board.
4. Reverse-polarity protection on the bus inputs: none drawn (it would add a MOSFET or diode per bus).
5. Per-channel fuse: fit the output fuse footprint? Which 80 V fuse, given the FKS 80V is being discontinued?
6. Total current per bus (40 A, 50 A with the feed): terminals and copper to match, or a lower stated bus limit?
7. Is a supply with a grounded positive ever needed? This design assumes all bus negatives are common.
8. Unit link: eight or sixteen units is enough? Drawn: sixteen.
