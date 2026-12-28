# Circuits and sums

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

## 1. One channel (13 copies)

```
 BUS --F1 16A--+-- RS 4 mohm --+------------- D  Q1 CSD19536KTT   S --+--------> OUT
               |   (Kelvin)    |                     G              |
               |   VIN       SENSE                   |              +-- D1 Schottky to GND (cathode at OUT)
               |   LM5069-1 ---- GATE ---------------+              +-- 220k/10k divider --> mux B
               |     |  |  |  \-- OUT pin to Q1 source               +-- LM5069 OUT
               |     |  |  +-- PGD --> expander, 10k to 3V3
               |     |  +-- PWR: 69.8k to GND; TIMER: 47 nF to GND
               |     +-- UVLO: 24.3k from VIN, 10.0k to GND, Qdis to GND
               |         OVLO: 100k from VIN, 4.02k to GND
               +-- INA281A2 across RS --> 1k --+-- mux A
                                               100 nF
 GATE --+-- 1k --+-- 47 nF 100 V to GND (and the slow-start branch, section 10)        (diode across the 1k, anode at the capacitor, to turn off fast)
```

**Enable.** Qdis (2N7002) pulls UVLO low unless firmware asks for the channel. Its gate is pulled up from the bus
through 1M and clamped at 10 to 12 V, so the channel is off whenever the logic supply is dead. Qen (2N7002, gate from
the expander, 100k to GND) pulls Qdis's gate low to enable. Expander pins are inputs at power-up, so every channel
starts off. The Qen sources go to ground through Qtrip, the over-temperature switch (section 9). After a fault latch, firmware re-arms by dropping the enable and raising it again.

## 2. Current limit and circuit breaker (RS = 4 mohm, 1%)

LM5069 current limit is 48.5 / 55 / 61.5 mV (min / typ / max):
I = 48.5/4 = **12.1 A**, 55/4 = **13.75 A**, 61.5/4 = **15.4 A** (plus 1% for the resistor).
Circuit breaker 80 / 105 / 130 mV: **20 / 26 / 32.5 A**, about 1 us.
Shunt loss: 10 A: 100 x 0.004 = 0.4 W; 15.4 A: 0.95 W. Use a 3 W four-terminal part.
Overload between 10 A and the limit is left to the fuse and to firmware (FIRMWARE section 5).

## 3. UVLO and OVLO

UVLO threshold 2.5 V, hysteresis current 21 uA. With R1 = 24.3k, R2 = 10.0k:
falling = 2.5 x (24.3 + 10)/10 = **8.58 V**; rising = 8.58 + 24.3k x 21 uA = **9.09 V**.
The LM5069 itself enables at 8.4 V typical, 9 V maximum, so a unit at the edge may need slightly more than 9 V.
R1 loss with Qdis on at 60 V: 3600/24300 = 0.15 W (use 1/4 W).
OVLO 2.5 V: 2.5 x (100 + 4.02)/4.02 = **64.7 V** off, falling 64.7 - 100k x 21 uA = **62.6 V**.
The OVLO pin (7 V maximum) is at 3.1 V even at 80 V.

## 4. Power limit, fault timer and safe operating area

MOSFET: TI CSD19536KTT, 100 V, junction rated **175 C** (datasheet), 2.4 mohm max, D2PAK.
While an output rises the MOSFET dissipates Vds x (V - Vds) / R into a resistive load, at most V x V / (4 R).

**Rated resistive start** (margin 1.3 on DC safe area, case 70 C):

| Bus | 13.8 V | 48 V | 57.6 V | 60 V |
|---|---|---|---|---|
| Largest resistive load at switch-on | 10 A | 8.5 A | 6.5 A | 6 A |
| Peak in the MOSFET | 35 W | 102 W | 94 W | 90 W |

Once on, every channel carries 10 A at any voltage.

**Power limit.** RPWR = 1.30e5 x RS x (P - 1.18 mV x VDS / RS), so P(VDS) = RPWR/520 + 0.295 x VDS.
The datasheet tolerance applied here is +/-24%. RPWR = **69.8k** (nearest 1% value to 69k) gives 107 W minimum,
152 W typical at 60 V and 188 W maximum.

**The hardware does not enforce the resistive rating.** A load above the table but below a particular unit's limit
still starts: 10 A at 57.6 V (144 W peak) trips on a low-limit unit but starts on a high-limit one, putting 30 V and
5 A on the MOSFET against 4.3 A allowed at a 70 C case (6.1 A at 25 C). Do not connect such a load. The firmware
watch in section 10 catches it while the ESP32 runs.

**Fault timer.** CT = **47 nF**, threshold 3.76/4/4.16 V, current 51/85/120 uA, capacitor +/-10%:
t = **1.3 / 2.2 / 4.2 ms**. Insertion delay: 47 nF x 4 V / 5.5 uA = 34 ms.

**Turn-on.** Gate source current 10/16/22 uA into 47 nF: dv/dt = **213 / 340 / 468 V/s**. The gate capacitor sees the
output plus about 12 V, so it must be rated **100 V** (the 50 V part first priced was wrong).

**Largest load capacitance**, normal start, power limit at minimum, ramp at maximum (numerical model):

| Other load during the ramp | 48 V | 57.6 V |
|---|---|---|
| none until the output is up | 3000 uF | 2000 uF |
| rated resistive load (8.5 A / 6.5 A) | 400 uF | 1000 uF |

The first row is set by DC safe area (at 57.6 V the MOSFET may pass about 1 A for the whole ramp), the second by the
power limit and timer. The design figure stays **1500 uF** for loads that draw nothing while starting.

**Safe operating area** (read by eye from the 25 C graph, about 15% uncertainty; derating to case temperature Tc is
(175 - Tc)/150: 0.70 at 70 C, 0.60 at 85 C):

| Event | Stress | SOA at 25 C | At 70 C case | At 85 C case |
|---|---|---|---|---|
| Start, 6.5 A at 57.6 V (treated as DC) | 28.8 V, 3.25 A | DC 6.1 A | 4.3 A, margin 1.31 | 3.7 A, margin 1.13 |
| Start, 8.5 A at 48 V (treated as DC) | 24 V, 4.25 A | DC 8.0 A | 5.6 A, margin 1.32 | 4.8 A, margin 1.13 |
| Hot short or start into a short, up to 4.2 ms | 60 V, 3.14 A | 6.3 A (between 1 ms 12 A and 10 ms 4.3 A) | 4.4 A, margin 1.40 | 3.8 A, margin 1.20 |

So **the case should be at or below 70 C** at switch-on. A rated start puts about 10 J (48 V) to 17 J (57.6 V, slow
corner) into the case, which by itself warms it several kelvin; do not start channels back to back into heavy loads.

**Constant-power loads** that start drawing at input voltage Von, while the bus is V, need both
P_load < 107 W x Von / (V - Von) (power limit) and P_load < Von x I / 1.3, I being the 70 C DC safe current at V - Von:

| Von | 57.6 V bus | 48 V bus |
|---|---|---|
| 36 V | 175 W | 300 W |
| 30 V | 105 W | 175 W |
| 18 V | 35 W | 55 W |

**Steady state.** RDS(on) 2.4 mohm max, about 4.1 mohm hot: 100 x 0.0041 = 0.41 W.

**Alternative, documented: IPB017N10N5LF** (linear FET, 150 C, D2PAK-7), RPWR 121k, CT 0.1 uF. It starts 10 A
resistive at any bus voltage and costs about 52 USD more per unit; see README, MOSFET options.

## 5. Measurement front end

- Current: INA281A2, gain 50, supply 3.3 V: 50 x 4 mohm = **0.2 V/A**; 10 A = 2.0 V; 13.75 A = 2.75 V.
  Common mode -4 to 110 V. Output cannot exceed its 3.3 V supply.
- Voltage: 220k/10k, 0.1%: divide by 23; 60 V = 2.61 V, 65 V = 2.83 V, 9 V = 0.39 V. Loss at 60 V: 16 mW.
  Thevenin 9.6k with 100 nF at the mux input: time constant about 1 ms.
- Mux A (current): CH1 to CH13, a 2.5 V reference, ground, one spare.
- Mux B (voltage): 13 outputs and 3 buses (16 of 16).
- CD74HC4067 at 3.3 V. Its guaranteed off leakage (several uA) would be tens of millivolts on a 9.6k source; typical
  is far lower. Measure it at bring-up; a low-leakage 16:1 mux is the fallback.

## 6. Bus inputs and logic supply

Per bus: fuse or breaker at the source (external), SMDJ60A TVS (60 V standoff; clamps near 97 V at full pulse
current, under the 100 V ratings with little room; unverified).
Each bus feeds a 100 V Schottky (diode-OR) into the LM5164 (6 to 100 V, 1 A): the board runs from any live bus, and
no bus can feed another.

LM5164 to 5 V: reference 1.2 V, RFB top 316k, bottom 100k: 1.2 x (1 + 3.16) = **4.99 V**.
RON (kohm) = VOUT x 2500 / fsw (kHz) = 5 x 2500 / 300 = 41.7, use 41.2k. On-time at 65 V = 5/(65 x 303 kHz) = 254 ns
(minimum 50 ns). L = VOUT (VIN - VOUT)/(VIN x fsw x ripple) = 5 x 60/(65 x 303k x 0.4 A) = 38 uH, use **47 uH**.
Add the datasheet's ripple-injection network (needed for stability; values not yet computed).
Load estimate at 5 V: 3.3 V LDO 0.4 A plus three isolated converters 0.45 A = 0.85 A of 1 A; measure it.

## 7. Battery and equipment ports (CAN and RS-485, separate)

Not tied to any battery maker. Each port has its own transceiver, isolated supply, isolated ground, termination,
protection and connectors, so both work at once.

- **CAN:** ESP32 TWAI controller, ISO1042 (5 Mbit/s, bus pins withstand +/-70 V DC). Jumper for 120 ohm
  termination, split 2 x 60.4 ohm with 4.7 nF. CAN TVS (for example PESD2CAN) and a common-mode choke footprint.
- **RS-485:** ISO1410 half duplex; DE and /RE tied, pulled low. Jumpers for 120 ohm termination and for bias (680 ohm
  to isolated 5 V and ground). Bus pins stand only +/-18 V, so add SM712 TVS and a series resettable fuse on A and B;
  a hard 57 V short onto the pair is not guaranteed survivable.
- **Connectors, each port:** a screw terminal (two signals, isolated ground, shield) in parallel with an RJ45 whose
  pins reach the signals through a small jumper field, because makers disagree on RJ45 pinouts. Example of one maker
  (Seplos 16S manual): CAN-H 4, CAN-L 5, RS485-A 2 and 7, B 1 and 8, ground 3 and 6.

## 8. Unit link (ganging)

A third port, separate from the two above: MCP2518FD CAN FD controller on its own SPI bus (2.7 to 5.5 V, SPI to
20 MHz, 40 MHz crystal), ISO1042, its own isolated 5 V, two RJ45 or screw connectors wired in parallel for daisy
chaining, a jumper for 120 ohm termination (fit at the two ends only).

The link carries CAN-H, CAN-L, the link's isolated ground and shield, and **no power**. The isolated grounds of all
units join through the link ground wire and touch no board ground, so units may sit on different negatives. Join the
shield to chassis at one end. Unit address: four jumpers or a DIP switch read by the expanders (0 to 15).

## 9. Temperature sensing and trip

**Sensors.** Eight TI TMP1075 (D package; +/-1 C maximum from -40 to 110 C) on the existing I2C bus at 0x48 to 0x4F,
100 nF each. Seven sit on ground copper within 10 mm of the MOSFET tabs, between the MOSFET and its shunt: between
CH1/2, 3/4, 5/6, 7/8, 9/10, 11/12, and at CH13. The eighth reads the air at the board edge near the ESP32, away from
power parts. No GPIO or mux input is used.

**Hardware trip.** All eight ALERT pins (open drain, active low) join with a 10k pull-up to 3V3 and drive the gate of
one more 2N7002, Qtrip. The sources of the 13 Qen transistors go to Qtrip's drain instead of ground. Any sensor over
its high limit turns Qtrip off and every channel drops, whatever the firmware or expander is doing. The sensor's
power-up limits are 80 C on and 75 C release (comparator mode), so it works before firmware configures it; firmware
lowers the release to 60 C. Cost: one 2N7002 and one resistor, about 0.14 USD.

It is not strictly required: the LM5069 already handles overcurrent without firmware, and the board's own heat is
bounded. It is fitted because it costs almost nothing and covers a hung ESP32 (channels otherwise stay on) with a hot
enclosure or a bad fuse contact. It does **not** cover a dead or unpowered sensor, or a broken ALERT track. With the
firmware dead, channels restart together when every sensor is below 60 C, which also re-arms latched LM5069 faults.

**Two sets of levels.** The **shutdown temperature** is a setting, **default 120 F (49 C)**, and is read here as the
air inside the enclosure, measured by the eighth sensor away from the hot parts. It is not the outside air and not a
MOSFET temperature. The seven sensors at the MOSFETs keep their own higher levels, set by the 70 C case that the SOA
sums in section 4 assume.

| Air sensor | Default | Action |
|---|---|---|
| Warn | 43 C (110 F) | report; clears below 40 C (104 F) |
| Shut down | 49 C (120 F), setting | all channels off, none may start |
| Restart | below 43 C (110 F) for 5 minutes | channels come back one at a time |

The restart and warn levels follow the setting, 6 K below it. Firmware also writes these two limits into the air
sensor, so its hardware trip enforces the setting if the ESP32 hangs later; until firmware has configured it, the
sensor's own 80 C applies.

**MOSFET-area sensors (estimates until measured).** Worst MOSFET case = reading + 5 K (sensor to tab, estimated)
+ 1 K (sensor error). Sensor self-heating is negligible (microamps).

| Level | Reading | Worst case temperature | Hot-short SOA margin there (CSD19536KTT) |
|---|---|---|---|
| Warn | 55 C | 61 C | 1.53 |
| Refuse to start | 62 C | 68 C | 1.43 |
| Shed channels | 68 C | 74 C | 1.35 |
| All off | 75 C | 81 C | 1.26 |
| Hardware trip | 80 C | 86 C | 1.19 |

The margins inherit the graph-reading uncertainty of about 15%. At the refuse-to-start level the rated resistive
starts still have a margin of about 1.3 before their own heating.

**At 49 C enclosure air, all 13 channels at 10 A (estimate).** Per channel: MOSFET 0.4 W, shunt 0.4 W, fuse F1
up to 0.6 W, clips and copper 0.3 W (a guess): 1.6 W, or 2.2 W with the output fuse; with about 4 W of logic, 25 W or
33 W in all. With about 10 K local rise above the enclosure air at the parts and 5 K from sensor to tab, a MOSFET
case is **about 65 C: 5 K under the 70 C limit** (hot-short SOA margin 1.47, and 110 K under the 175 C junction
rating). So the air shutdown acts before the parts reach their limit, if the estimates hold.

A closed box of roughly 300 x 200 x 80 mm (about 0.7 K/W) sits 18 to 23 K above outside air at full load, so 49 C
inside is reached at about **26 to 31 C (79 to 88 F) outside** with everything at 10 A. Real loads should be far
lighter. If 120 F was meant as outside air, that needs a sensor outside the box. Measure before trusting these
figures; more enclosure area or venting is the fix if they hold.

## 10. Slow start and the two start levels

**Slow start is possible.** The gate capacitor sets the ramp; the LM5069 limits still act, and its timer runs only
while limiting, so a long ramp does not time out. Two levels, chosen per channel by the ESP32 **while the channel is
off**:

- **Normal (default, also when nothing is configured):** 47 nF. 340 V/s typical (213 to 468).
- **Slow (capacitor feeding):** a further 220 nF, 100 V, to ground through a BSS123 (100 V; a 2N7002's 60 V is not
  enough, since the open node follows the gate up). About 60 V/s (34 to 92): 57.6 V in about 1 s, up to 1.7 s.

The BSS123 gates go to a third TCA9539 (0x76; three spare outputs, used in section 13) with 100k to ground each: no ESP32 pin is needed (the first two
expanders are full). Switching the level while a channel is on would dump the gate into the empty capacitor and put
the MOSFET into its linear region, so firmware must never do it. A fault turn-off has the larger capacitor to drain
with 2 mA, about 1 ms more.

**Largest capacitance** with nothing else drawing until the output is up:

| Level | 48 V | 57.6 V |
|---|---|---|
| Normal | 3000 uF | 2000 uF |
| Slow | 15000 uF | 10000 uF |

(70 C case, margin 1.3 on DC safe area, fastest ramp. 10000 uF at 57.6 V puts 17 J into the MOSFET.)

**Slow is for capacitance only.** A load drawing during the ramp dissipates for five times longer. A rated resistive
load would put about 50 J (typical ramp) to 100 J (slowest) into the MOSFET, a case rise of roughly 25 to 50 K at an
assumed 2 J/K, which is outside the safe area from a warm start: never use slow with resistive loads. A DC-DC
converter that starts drawing mid-ramp has the same power ceilings as in section 4 and heats for longer; an input
that rises slowly can also make some converters start and drop out repeatedly. An unloaded converter (Orion-Tr:
under 80 mA) is no problem. So **slow is not the default**.

**Firmware watch (a backup, never the protection).** Mux A and mux B share the address lines, so while one channel
starts the ADC can stay on its address and read current and output voltage about every millisecond. From these and
the bus voltage firmware computes MOSFET power P = (Vbus - Vout) x I and its running sum, the energy. It drops the
enable if:

- normal: P above 105 W for 20 ms (catches a resistive load much above the table);
- slow: P above 60 W for 50 ms;
- either: energy above 30 J; or output not above 90% of the bus after 0.6 s (normal) or 3 s (slow); or current
  flowing with the output not rising.

**Load capacitance estimate.** Early in the ramp, I = C x dV/dt + V/R, so a straight-line fit of current against
voltage gives C (from the offset) and R (from the slope). With +/-50 mA current error it is rough, and useless below
a few hundred microfarad at the normal ramp. Report it, and suggest slow above 1000 uF.

**Retry.** Off by default. A channel set to "auto" may retry once, after 30 s, in slow, only if the failed normal
start showed capacitive current and no resistive part or short.

**Why the ESP32 does not drive the gate itself.** It is not worth building: the ADC is shared through muxes, the
MOSFET's linear gate range is narrow and steep, 13 more control outputs would be needed, and a hung ESP32 could
leave a MOSFET partly on below the power limit, where no timer runs. With capacitor ramps a hang loses only the
watch; the ramp still finishes under the LM5069.

**Cost (estimate):** BSS123, 220 nF 100 V and 100k per channel, about 0.21 USD; one TCA9539 (1.72) and its capacitor
per board; about **4.50 USD per unit**.

## 11. Lead candidate controller: TPS48111-Q1 (not yet the design)

From TI SLUSEE5E (revised April 2026). Sections 1 to 10 still describe the LM5069 design; nothing here is built or
measured.

### One channel

```
 BUS --F1--+--[RS 4 mohm]--+---------- D Q1 CSD19536KTT S --+---> OUT (PDS5100 to ground)
           |               |                G              |
          100R            CS-        PD ----+-- 560k -- PU |
           |  RISCP 5.9k                    |              +-- SRC ; CBST 470 nF BST to SRC
          CS+ --/\/\-- ISCP              47 nF, 100 V + 10R to ground
 BUS -- 100R -- VS (1 uF to ground)
 BUS -- R -- Qp (100 V) -- OUT, gate from G        pre-charge path, not through RS
```

| Item | Value | Result |
|---|---|---|
| RSET (VS side of RS to CS+) | 100 ohm 1% | sets all three below |
| IWRN, over-current | 22.1k | 13.5 A (about 12.8 to 14.2) |
| TMR | 68 nF, 100k across it | trips after about 1 ms, latches off |
| ISCP, short circuit | 5.9k, 1 nF to CS- | 25 A (about 22 to 28), off in 1.2 us typ, 1.6 max |
| IMON | 5.6k, 10 nF | gain 50.4: 2.02 V at 10 A, offset +/-50 mA, gain +/-2% |
| EN/UVLO | divider from the bus | 8.5 V as in section 3 |
| PU resistor and gate capacitor | 560k, 47 nF | about 340 V/s (270 to 400) |
| INP | ESP32 enable, 1k in series, 100k to ground | |

**IMON replaces the INA281.** It is good to the same +/-50 mA and ends in the same mux input. It does not see the
pre-charge path.

**No over-voltage pin.** The TPS48111-Q1 gave that pin to INP_G. A reference or zener and a transistor pulling
EN/UVLO low above 64.7 V are needed. (The TPS48110-Q1 has the pin but no pre-charge driver and a 4 us trip.)

### Second start level: pre-charge

INP_G turns on Qp, which charges the load through R; after the output is within a few volts, INP closes Q1.
R = 100 ohm, wirewound, pulse rated for 20 J: 0.58 A and 33 W at the first instant; 10000 uF takes about 5 s and
puts 17 J into R and nearly nothing into Q1. Qp is a small 100 V MOSFET (not selected).

The part does not protect this path: a shorted output leaves 33 W in R, and a trip of Q1 does not switch G off.
Drive INP_G through a capacitor (with a resistor to ground at the pin) so that a hung ESP32 cannot hold it for more
than about 5 s. A load that draws current during pre-charge forms a divider and does not come up: capacitors only.
About 1.20 USD per channel (estimate), against 0.21 for the switched gate capacitor of section 10, which also works
with this part; INP_G still needs its own expander output.

### Resistive start at 57.6 V

The source follows the gate, so into resistance R the MOSFET dissipates (57.6 - v) x v / R, at most 57.6 x I / 4
for a final current I. Nothing limits it but the ramp. CSD19536KTT DC safe area at 28.8 V is 6.1 A = 176 W at 25 C
case, 123 W at 70 C.

| Final current | Peak MOSFET power | Margin on DC safe area, 70 C |
|---|---|---|
| 6.5 A | 94 W | 1.31 |
| 8 A | 115 W | 1.07 |
| 10 A | 144 W | 0.85 |
| 14 A (overload, under the trip) | 202 W | 0.61: the MOSFET is likely destroyed |

So the rating at 57.6 V stays **6.5 A**, as with the LM5069. A ramp of about 10 ms would move the comparison to the
10 ms safe area (at least 258 W at 25 C, 180 W at 70 C: 1.25 for 10 A), but 500 uF on the output then adds nearly
3 A of charging current and removes the margin. Not adopted.

### Voltage

Recommended maximum 80 V, absolute maximum 100 V; the MOSFET is 100 V. The SMDJ60A conducts from 66.7 to 73.7 V and
clamps at 96.8 V only at its full 31 A pulse; at 10 A it is near 81 V (interpolated). 96.8 V leaves about 3 V, and
less across Q1 with the output below ground. A 5.0SMDJ60A has about half the slope (about 85 V at 31 A, estimate)
and is the proposed bus TVS. There is no lower-voltage TVS that still stands off 60 V. The surge the site can
deliver is not known: measure or specify it. The LM5069 design has the same 100 V limits.

### RF: transmitters nearby and on the same supply

The datasheet gives no charge pump frequency and no emission or immunity figures. The pump runs in bursts (on below
about 11.7 V of BST, off above 12.3 V), so its noise is irregular rather than one fixed line.

- False trips are the main risk: the comparators see 54 and 100 mV across 4 mohm. RF on CS+, CS-, ISCP or IWRN that
  rectifies can trip in 1.2 us, and the channel stays latched off.
- At the pins: ferrite beads (1 kohm at 100 MHz class) in CS+ and CS- (their DC resistance adds to the IMON error,
  so keep it small and equal to the datasheet's equations), 100 pF from each to ground, 1 nF ISCP to CS-, 10 pF on
  IWRN, 100 ohm and 1 uF on VS, 1k and 100 pF on INP, INP_G and EN, 10 nF on IMON.
- Gate: 10 ohm in series with the gate and with the 47 nF capacitor. The 560k node must be very short.
- Layout: four layers with an unbroken ground plane, Kelvin traces as a tight pair, CBST at the pins, supply and
  return side by side, ferrite or common-mode choke and capacitor to chassis at each output terminal.
- Test before release: transmit at full power on the lowest and highest bands into the same supply and next to the
  box, with every channel on and at 10 A: no trips; then listen on a receiver with the channels on and off.

## 12. A large input capacitance (converter feed)

For the LM5069 design. The example is the Victron Orion-Tr 48/48-6A, from Victron's datasheet (Dutch edition; the
English link was dead) and manual:

- input 32 to 70 V, shuts down at 28 V, restarts at 30 V; under 80 mA with no output load, under 200 uA when off by
  the remote input;
- remote on/off: a two-pin green connector with a wire bridge. A switch in place of the bridge (under 100 mA) turns it
  on when closed; the right-hand pin fed from battery plus also turns it on;
- **input capacitance: not published.** The voltage across the remote pins is not published either.

**Hold the converter off while its input charges.** Loaded, it would start at 30 V and draw about 10 A with 28 V still
across Q1, some 280 W: far outside the safe area. Held off, the ramp sees only capacitance. Fit a photo-MOSFET switch
(section 13) across the remote pins in place of the bridge, open by default. Close it when the output is within 1 V of the bus and the current is near zero.

| Way to charge | Extra parts | Limits |
|---|---|---|
| **Slow level (section 10), one continuous ramp** | none | 10000 uF at 57.6 V, 15000 uF at 48 V |
| Bigger slow capacitor on channel 13 (1 uF, about 15 V/s) | none, one value | about 40000 uF, about 4 s, 66 J into Q1 |
| **Pulsed enable, firmware only** | **none** | any capacitance; time grows with it |
| Resistor and small FET across Q1 | about 1.50 USD (estimate) | nearly nothing into Q1 |

A longer ramp only helps capacitance: the energy into Q1 stays C V^2 / 2 but is spread out. It makes a load that
draws during the ramp worse. The current sense only observes; it does not limit anything.

### Pulsed enable

The ESP32 enables the channel at the **normal** level, watches the output, disables it, waits, and repeats. The output
capacitance keeps its charge between pulses. No PWM: about two pulses a second.

- **Each pulse.** The gate capacitor starts from zero, so Q1 conducts only after (Vout + 3 V) / 340 V/s: 10 to 180 ms
  of waiting. Then it conducts until the ESP32 has seen Vout rise 1 V (about 3 ms) or the LM5069 latches off.
- **Fault timer.** When the capacitance is large enough for the power or current limit to act, CT runs: 2.2 ms typical
  (at most 4.2 ms), then the LM5069-1 latches off. A latched channel restarts when UVLO is pulled low with the TIMER
  pin below 0.3 V, about 70 ms after. Off time: 0.5 s. The insertion delay happens only when the bus powers up.
  The -2 (auto-retry) part is not needed, and the -1 stays.
- **Power and temperature.** MOSFET power is never above the LM5069 power limit (151 W typical, 187 W worst at
  57.6 V). Even if held, that is 75 K junction above case (0.4 K/W): at most 145 C from a 70 C case. A pulse of 2 to
  4 ms is well inside the 1 ms and 10 ms safe areas. One pulse is at most 0.8 J, and 1 W average warms the case little.
- **Time.** At least 58 pulses (30 s) to reach 57.6 V. With the limit acting, about C V^2 / 2 / 0.33 J pulses:
  40000 uF about 2 minutes, 100000 uF about 5 minutes.
- **Leakage** between pulses (converter under 200 uA, plus the output diode) costs under 0.1 V per minute at
  10000 uF or more.
- **Done** when Vout is within 1 V of the bus and the current is near zero. **Give up** if Vout stops rising: a short
  or a load.
- **If the ESP32 hangs:** with the enable low, or the LM5069 latched, nothing happens. With the enable high during a
  pulse the ramp carries on: above about 35000 uF the fault timer ends it, but between 10000 and 35000 uF the limit
  may not stay active to the end, and Q1 can spend up to 0.2 s above its DC safe area. That band is the weak spot.
- **RF:** each pulse is one gate-ramped current step, turned off in under a millisecond: audible clicks on a nearby
  receiver during the charge, then nothing.

**Chosen by the project owner: the resistor path (section 13).** Pulsed enable stays here as the alternative that
needs no parts; it is not used and not tested.

## 13. Pre-charge on the converter feed (channel 13) and two switch outputs

### Pre-charge path

```
 SENSE (after RS) --+---- S  Qp ZXMP10A13F (P, 100 V)  D ---- Rp 680 ohm 10 W ---- OUT13
                    |        G
                    +-100k---+--- 22k --- Qdrive (BSS123) --- Qtrip node
                    +-12 V zener (G to S)     gate: expander 3 P15, 100k to ground
```

Off unless asked: with the expander pins as inputs, or the logic supply dead, Qp is off. The over-temperature switch
Qtrip (section 9) removes it too. Gate drive is 7.4 V at a 9 V bus and 12 V (zener) from about 15 V up.

**Why 680 ohm 10 W, not 470 ohm 7 W.** Into a permanent short the resistor takes the whole bus: at 60 V, 470 ohm is
7.7 W, and 8.9 W at the 64.7 V over-voltage limit. 680 ohm is 5.3 W at 60 V and **6.2 W at 64.7 V**. Yageo SQP10AJB-680R
(cement wirewound) is 10 W at 40 C, derating to about 8.7 W at 70 C (read from the datasheet curve). It survives a
short for good. It runs very hot doing so (well over 100 K rise): stand it off the board, away from electrolytics
and temperature sensors. 680 ohm is also the top of that series' range.

| Into 10000 uF at 57.6 V | |
|---|---|
| First current | 85 mA |
| Time constant | 6.8 s |
| Within 3 V of the bus | about 20 s |
| Energy in Rp | 17 J |

40000 uF takes about 80 s. Qp is fully on throughout and dissipates about 10 mW.

**Sensing.** The path comes off after the shunt, so the INA281 sees it, but 85 mA is only 17 mV at the INA281 output,
about the size of the error. Firmware therefore takes the current as (Vbus - Vout) / 680 from the two voltage
readings; the shunt only shows a gross fault.

**Settled:** Vbus - Vout of 3 V or less. It need not be nearer: while Q1 is off, its gate-clamp zener and the
LM5069's 2 mA gate pull-down draw from the output, about 1.4 V across 680 ohm (to be measured), plus the output
diode's leakage.

**Abort** (open Qp, report): Vout under a quarter of the bus after 10 s (short, or a load); Vout rising less than
0.5 V in 30 s while unsettled; not settled after 5 minutes.

**Sequence:** switch outputs open; check OUT13 reads near zero; Qp on; wait for settled; enable Q1 (normal level;
it has 3 V to close); Qp off; close the switch output for the converter.

**If the ESP32 hangs or resets**, the expander holds its outputs, so Qp may stay on. That is safe for Rp. The output
is then live through 680 ohm, at up to the bus voltage and 95 mA, although the channel reads "off". There is no
hardware on-time limit.

**Channels 1 to 12: not fitted, no footprint.** Fitted it would be about 1.50 USD a channel (about 18 USD) plus a
fourth TCA9539; a bare footprint costs no parts but about 6 square cm of board each for the resistor. A channel with
a large capacitance has the slow start level (section 10).

### Two isolated switch outputs

Two Toshiba TLP172GM photo-MOSFETs (normally open, 350 V, 110 mA) on a four-pin screw connector: floating dry
contacts, either polarity, for a Victron remote on/off and the like. LED driven from expander 3, P16 (SW1) and P17
(SW2), through 390 ohm (about 4.5 mA), 10k across the LED. No ESP32 pin beyond the I2C bus. The datasheet was not
obtained: voltage and current are from distributor listings; check trigger current and on resistance.

They are signal contacts, not power switches: wired across a supply with no load they fail. A ferrite bead in each
lead at the connector.

**Default: open**, at power-up, with the logic supply dead, and until firmware closes them (an ESP32 reset keeps the
last state). **One wiring deadlocks:** if a converter switched by SW1 or SW2 is the only source of every bus that
powers this board, the board can never start it. Leave the converter's wire bridge in place then, or keep another
bus powered. A converter fed from channel 13 cannot deadlock: the bus feeding that channel already powers the board.

