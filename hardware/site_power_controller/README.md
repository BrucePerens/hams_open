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

- Two isolated, normally-open switch outputs (for a converter's remote on/off and the like).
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

Channel 13 has a resistor pre-charge for a converter's input capacitance, and the unit has two isolated switch outputs
to hold such a converter off meanwhile (CIRCUIT section 13).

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

One unit with the CSD19536KTT: **297 USD** of parts. With PSMN3R7-100BSE: **294 USD**, since the MOSFET line falls
only by 2.60 USD (and the rated start at 57.6 V falls from 6.5 A to 5.3 A). Line totals from PARTS.md:

| Item | Qty | USD | Share | Possibly cheaper |
|---|---|---|---|---|
| MOSFET: CSD19536KTT (PSMN3R7: 48.23) | 13 | 50.83 | 17% | no |
| LM5069 | 13 | 38.48 | 13% | TPS2490, see Controller alternatives |
| PDS5100 output Schottky | 13 | 35.49 | 12% | a commodity 100 V 5 A part (SS510 class), price not looked up; check its surge rating |
| Screw terminals (estimate) | 20 | 24.00 | 8% | not priced from a distributor yet |
| INA281A2 | 13 | 20.41 | 7% | no: needs a 65 V or higher common-mode range |
| F1 cartridges and clips | 13 + 26 | 11.54 | 4% | no |
| ISO1042 | 2 | 9.08 | 3% | |
| 4 mohm shunt | 13 | 6.89 | 2% | |
| Bus terminals | 6 | 6.78 | 2% | |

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

**F1: 5 x 20 mm ceramic fuse, Schurter SPT, time-lag, 16 A (0001.2516), in two Keystone 3517 board clips** (chosen by
the project owner over the dearer 6.3 x 32 mm and 80 V blade parts). About 0.89 USD per channel: fuse 0.46 (10 up)
and clips 0.21 each (TME listings). About 11.50 USD per unit.

F1 opens only after something has failed. A shorted output with a working MOSFET is cut by the LM5069 in about a
microsecond, far inside F1's melting time, and the LM5069 limits the current to 12.1 to 15.4 A. F1 is for a MOSFET
that has failed shorted.

**Voltage and breaking capacity** (SPT 5x20 datasheet):

| Rating | DC voltage | DC breaking (UL) |
|---|---|---|
| 5, 6.3 A | 150 V | 1500 A |
| 8, 10 A | 150 V | 1500 A |
| 12.5, 16 A | 125 V | 1000 A (the footnote also lists 1500 A; take the lower) |

125 V covers every bus this board accepts. **1000 A may be less than the battery can deliver**: a LiFePO4 pack with
its wiring is good for roughly 1.5 to 5 kA (estimate). F1 is only asked to break that when the MOSFET has already
failed shorted and there is a hard short close to the output terminal. It may then shatter or keep arcing.

- **Required: a fuse or breaker at the source of each bus** (40 to 50 A) whose DC breaking capacity covers the
  battery's short-circuit current, for example class T. It is the backup. F1, the smaller fuse, still melts first, so
  the source fuse does not spare F1: it ends a fault F1 fails to clear, if the arc draws enough to open it.
- A cover over the fuses, to contain a rupture.
- This is not a full guarantee. Where it matters, fit the 6.3 x 32 mm Schurter SHT 16 A (8020.5023: 400 V, 1000 A;
  20 kA at 63 V), about 1.30 USD plus clips; it needs a different footprint.

**Clips.** The 3517 is listed at 15 A, for 5 mm fuses (distributor listings; the maker's drawing was not read).
The channel is rated 10 A; a sustained overload just under the upper current limit can reach 15.4 A, 0.4 A over the
clip rating, until firmware drops the channel.

**Lower-voltage 5 x 20 fuses (12 V, 32 V) are acceptable only on a bus that never exceeds their DC rating**, counting
charging voltage: a "12 V" part does not cover a 13.8 V supply or a 12 V battery on charge (14.6 V for LiFePO4). Use
only parts with a published DC rating. The board cannot check which fuse is fitted, and changing a bus voltage means
checking every fuse on that bus. **Silkscreen** beside each group of fuses:

    FUSE 5x20 CERAMIC 16A MAX. DC RATING >= HIGHEST BUS VOLTAGE (48 V BUS: 125 V)
    BUS ___ V

with the bus voltage written in at installation.

| Option (all 13 channels) | DC rating, breaking | Per unit, USD |
|---|---|---|
| **SPT 5 x 20 16 A and two 3517 clips** | **125 V, 1000 A** | **about 11.50** |
| SHT 6.3 x 32 16 A and two 3529 clips | 400 V, 1000 A; 63 V, 20 kA | about 26 (clips estimated) |
| Littelfuse 477 5 x 20 16 A and clips | 400 V, 300 to 400 A | about 40 |
| 80 V ATO blade and holder | 80 V, 1000 A | 134 |

A fuse on each channel is kept, rather than one per bus: one per bus would leave a failed channel protected only at
40 to 50 A, above what its tracks and terminal are sized for, and its opening would drop every channel on the bus.

**Glass fuses rated "120 VAC" or 250 VAC: not usable.** They have no DC rating. A DC arc has no current zero to go
out at, so an AC rating says nothing about 60 V DC. Littelfuse 312 (3AG glass) is rated only 32 V from 12 A up and
AC only below; Schurter FSF 5 x 20 glass is 250 V AC only, 35 to 100 A breaking, up to 10 A.

### Optional per-channel output fuse

A second pair of 3517 clips between the MOSFET and each output terminal: about 0.43 USD per channel, plus the fuse.
When none is wanted, a link must bridge the clips. It is in the same current path as F1, so it is useful only **sized
below F1 to protect a particular load's wiring**:

| Continuous load | Output fuse (SPT time-lag, run at 70% of rating or less) |
|---|---|
| up to 3.5 A | 5 A |
| up to 4.4 A | 6.3 A |
| up to 7 A | 10 A |
| up to 8.7 A | 12.5 A |
| up to 10 A | 16 A (same as F1: adds nothing; fit a link) |

On a short the LM5069 acts first, so the output fuse opens only on a sustained overload under the 12 to 15 A limit,
or if the MOSFET has failed shorted. The voltage and silkscreen rules above apply to it too.

## Controller alternatives to the LM5069

The LM5069 costs about 3 USD per channel and does the one job that keeps the MOSFET alive during switch-on and
shorts without firmware: it limits current and MOSFET power and then latches off. Prices are about 10 pieces,
2026-12-28.

| Option | USD per channel | 60 V plus surge | What is lost or changes |
|---|---|---|---|
| **LM5069-1 (chosen)** | 2.96 | 9 to 80 V | nothing |
| TPS2490 hot swap | about 2.06 (Mouser, DigiKey; stale) | 9 to 80 V, 100 V max | keeps current and power limit, latch; no over-voltage pin, so OVLO needs another circuit |
| LM5060 protection controller | 2.03 (TME) | 65 V top, 75 V max only when off | no current or power limit; too little margin above 60 V |
| TPS4811 gate driver with monitor | about 4 to 5; replaces INA281 (1.57) | 80 V, 100 V max | short-circuit trip and timer, no power limit; ramp set by outside parts |
| TPS4800 gate driver | not priced at a maker's distributor | 95 V, 100 V max | as TPS4811 without the current monitor |
| Infineon BTH50015 smart switch | 6.09 (DigiKey, none in stock); replaces MOSFET and INA281 | 54 V, 60 V extended, 70 V max | no margin at 60 V |
| TPS1685 eFuse with MOSFET inside | 6.80 (Mouser); replaces MOSFET, shunt, INA281 | 80 V, 92 V max | holds only 0.5 A while starting: cannot start a resistive load |
| Gate driver and comparator, ESP32 supervising | about 1 to 2 plus small parts (estimate) | by design | a comparator trips with firmware hung, but no power limit unless it is designed and proven |

Slow start and resistive start: with TPS2490 they behave as now. With TPS4811 or a discrete driver the same gate
capacitors give the same ramp, but nothing limits MOSFET power if the load is heavier than rated, only the
short-circuit trip. A firmware watch cannot replace that.

**Lead candidate: TPS48111-Q1** (preferred by the project owner; CIRCUIT section 11). About 4.89 USD singly and 2.80
in volume at Mouser (no 10-piece price found), and it replaces the INA281. Against the LM5069 plus INA281 (4.53) the
saving is only about 0.5 to 1.5 USD per channel before the added parts. It is **worse** than the LM5069 in that:

- it has no power limit: a load between the rated start current and the trip can destroy the MOSFET at switch-on,
  after which only F1 (16 A) is left;
- it has no current limit: too much capacitance for the ramp trips it instead of being limited;
- it has no over-voltage pin (that circuit must be added);
- the pre-charge path is unprotected by the part.

It is better in: ramp accuracy, settable trip levels and built-in current measurement. The LM5069 design stays in
sections 1 to 10 until this is decided.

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
5. Fit the optional output fuse footprint?
6. Total current per bus (40 A, 50 A with the feed): terminals and copper to match, or a lower stated bus limit?
7. Is a supply with a grounded positive ever needed? This design assumes all bus negatives are common.
8. Unit link: eight or sixteen units is enough? Drawn: sixteen.
