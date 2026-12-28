# Circuits and sums

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

## 1. One channel (13 copies)

```
 BUS --F1 15A--+-- RS 4 mohm --+------------- D  Q1 IPB017N10N5LF  S --+--------> OUT
               |   (Kelvin)    |                     G              |
               |   VIN       SENSE                   |              +-- D1 Schottky to GND (cathode at OUT)
               |   LM5069-1 ---- GATE ---------------+              +-- 220k/10k divider --> mux B
               |     |  |  |  \-- OUT pin to Q1 source               +-- LM5069 OUT
               |     |  |  +-- PGD --> expander, 10k to 3V3
               |     |  +-- PWR: 121k to GND; TIMER: 0.1 uF to GND
               |     +-- UVLO: 24.3k from VIN, 10.0k to GND, Qdis to GND
               |         OVLO: 100k from VIN, 4.02k to GND
               +-- INA281A2 across RS --> 1k --+-- mux A
                                               100 nF
 GATE --+-- 1k --+-- 47 nF to GND        (diode across the 1k, anode at the capacitor, to turn off fast)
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

Requirement: start a 10 A resistive load (6 ohm at 60 V). While the output rises, the MOSFET dissipates
Vds x (V - Vds) / R, at most V x V / (4 R) = **150 W** (Vds = 30 V, 5 A); 174 W at the 64.7 V OVLO point.

**Power limit.** RPWR = 1.30e5 x RS x (P - 1.18 mV x VDS / RS), so P(VDS) = RPWR/520 + 0.295 x VDS.
The datasheet tolerance (19 to 31 mV for 25 typical, measured at another setting) applied here is +/-24%.
RPWR = **121k** gives 250 W typical at 60 V (310 W maximum) and 184 W minimum at 30 V: above the 150 W the load
needs, with room for capacitance. Sense voltage is 17 mV at 60 V, well above the 5 mV accuracy floor.

**Fault timer.** CT = **0.1 uF**, threshold 3.76/4/4.16 V, current 51/85/120 uA, capacitor +/-10%:
t = **2.8 / 4.7 / 9.0 ms**. Insertion delay: 0.1 uF x 4 V / 5.5 uA = 73 ms.

**Turn-on.** Gate source current 10/16/22 uA into 47 nF: dv/dt = **213 / 340 / 468 V/s**; 60 V takes 0.13 to 0.28 s.
A resistive load alone does not reach the power limit, so the timer does not run. With 10 A resistive plus 1500 uF,
a step-by-step numerical model (limit at minimum, ramp at maximum) reaches 60 V with a peak of 172 W. The same model
trips at RPWR = 100k and passes from 118k.

**Safe operating area** (IPB017N10N5LF, read by eye from the 25 C graph, about 15% uncertainty; derating to case
temperature Tc is (150 - Tc)/125: 0.64 at 70 C, 0.52 at 85 C):

| Event | Stress | SOA at 25 C | At 70 C case | At 85 C case |
|---|---|---|---|---|
| Start, 10 A resistive (treated as DC, though it lasts under 0.3 s) | 30 V, 5 A | DC 10.5 A | 6.7 A, margin 1.34 | 5.5 A, margin 1.09 |
| Hot short or start into a short, up to 9 ms | 60 V, 5.2 A | 10 ms 10.8 A | 6.9 A, margin 1.33 | 5.6 A, margin 1.08 |

TI suggests 1.3, so **the case must stay at or below 70 C**. Heat per start: V x V x T / (6 R) = 18 J typical, 28 J
at the slowest ramp. Do not start channels back to back into heavy loads; how long the board needs between starts is
a bring-up measurement.

**Why not the CSD19536KTT, or two of them.** Its graph gives 5.7 A DC at 30 V and 4.3 A for 10 ms at 60 V (25 C):
after derating, below both stresses above. Two in parallel on one gate do not double this. In linear operation the
device with the lower threshold voltage takes more current, heats, and takes still more, so the safe area of only one
device can be counted. IPB033N10N5LF, the smaller linear FET, reads about 6 A DC at 30 V: too little.

**Constant-power loads** that start drawing at input voltage Von now need roughly
P_load < Pmin x Von / (V - Von), with Pmin = 0.76 x P(V - Von): Von = 36 V, V = 57 V: about 310 W.

**Steady state.** RDS(on) 1.7 mohm max, about 3 mohm hot: 100 x 0.003 = 0.3 W.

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

| Level | Reading | Worst case temperature | Hot-short SOA margin there (IPB017N10N5LF) |
|---|---|---|---|
| Warn | 55 C | 61 C | 1.5 |
| Refuse to start | 62 C | 68 C | 1.35 |
| Shed channels | 68 C | 74 C | 1.26 |
| All off | 75 C | 81 C | 1.15 |
| Hardware trip | 80 C | 86 C | 1.06 |

The margins inherit the graph-reading uncertainty of about 15%, so the upper two levels have little or none to spare
for a short at that moment.

**At 49 C enclosure air, all 13 channels at 10 A (estimate).** Per channel: MOSFET 0.3 W, shunt 0.4 W, fuse F1
0.6 W, holder and copper 0.3 W (a guess): 1.6 W, or 2.2 W with the output fuse; with about 4 W of logic, 25 W or
33 W in all. With about 10 K local rise above the enclosure air at the parts and 5 K from sensor to tab, a MOSFET
case is **about 64 C: 6 K under the 70 C limit** (hot-short SOA margin 1.43, and 86 K under the 150 C junction
rating). So the air shutdown acts before the parts reach their limit, if the estimates hold.

A closed box of roughly 300 x 200 x 80 mm (about 0.7 K/W) sits 18 to 23 K above outside air at full load, so 49 C
inside is reached at about **26 to 31 C (79 to 88 F) outside** with everything at 10 A. Real loads should be far
lighter. If 120 F was meant as outside air, that needs a sensor outside the box. Measure before trusting these
figures; more enclosure area or venting is the fix if they hold.
