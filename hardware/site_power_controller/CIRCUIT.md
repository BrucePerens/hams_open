# Circuits and sums

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

## 1. One channel (13 copies)

```
 BUS --F1 15A--+-- RS 4 mohm --+------------- D  Q1 CSD19536KTT  S --+--------> OUT
               |   (Kelvin)    |                     G              |
               |   VIN       SENSE                   |              +-- D1 Schottky to GND (cathode at OUT)
               |   LM5069-1 ---- GATE ---------------+              +-- 220k/10k divider --> mux B
               |     |  |  |  \-- OUT pin to Q1 source               +-- LM5069 OUT
               |     |  |  +-- PGD --> expander, 10k to 3V3
               |     |  +-- PWR: 30.1k to GND; TIMER: 0.22 uF to GND
               |     +-- UVLO: 24.3k from VIN, 10.0k to GND, Qdis to GND
               |         OVLO: 100k from VIN, 4.02k to GND
               +-- INA281A2 across RS --> 1k --+-- mux A
                                               100 nF
 GATE --+-- 1k --+-- 47 nF to GND        (diode across the 1k, anode at the capacitor, to turn off fast)
```

**Enable.** Qdis (2N7002) pulls UVLO low unless firmware asks for the channel. Its gate is pulled up from the bus
through 1M and clamped at 10 to 12 V, so the channel is off whenever the logic supply is dead. Qen (2N7002, gate from
the expander, 100k to GND) pulls Qdis's gate low to enable. Expander pins are inputs at power-up, so every channel
starts off. After a fault latch, firmware re-arms by dropping the enable and raising it again.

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

RPWR = 1.30e5 x RS x (P - 1.18 mV x VDS / RS). Lowest sensible P keeps the sense voltage at 5 mV:
P = 5 mV x 60 V / 4 mohm = 75 W. RPWR = 520 x (75 - 17.7) = 29.8k, use **30.1k**.
P(VDS) = 30100/520 + 0.295 x VDS: 76 W at 60 V, 72 W at 48 V, 62 W at 13.8 V.
The datasheet tolerance (19 to 31 mV for 25 typical, at another setting) applied here gives 57 to 94 W at 60 V.

Timer, CT = 0.22 uF, threshold 3.76/4/4.16 V, current 51/85/120 uA:
t = CT x V / I = **6.9 / 10.4 / 17.9 ms** (19.7 ms with +10% capacitor). Insertion delay: 0.22 uF x 4 V / 5.5 uA = 160 ms.

Worst hot short: 94 W at 60 V = 1.57 A for up to 20 ms. CSD19536KTT at 60 V, read from the graph (25 C case): about
4.3 A for 10 ms and 1.9 A DC, about 3.3 A for 20 ms. Derated to an 85 C case, (175 - 85)/150 = 0.6: **2.0 A**, a
margin of 1.27 (1.48 at 70 C). TI suggests 1.3, so the case must stay below about 80 C.

**Turn-on.** Gate source current 10/16/22 uA into 47 nF: dv/dt = **213 / 340 / 468 V/s**; 60 V takes about 0.18 s.
Inrush into the largest allowed 1500 uF: 1500e-6 x 468 = 0.70 A, 42 W at 60 V: below the lowest power limit, so the
timer does not run. 1500 uF is the stated limit.

**What this does not start.** While the output rises the MOSFET drops the rest of the voltage. A resistance R makes
the MOSFET dissipate up to V x V / (4 R), so it must be under about 55 W: full 10 A at 13.8 V (34 W), at most 4.6 A
at 48 V and 3.8 A at 60 V. A constant-power load that begins drawing at input voltage Von needs roughly
P_load < 55 x Von / (V - Von) (Von = 36 V, V = 57 V: under 94 W). Start converters unloaded, then their loads.

**Steady state.** RDS(on) 2.4 mohm max, about 3.8 mohm hot: 100 x 0.0038 = 0.38 W; about 15 K rise at 40 K/W.

## 5. Measurement front end

- Current: INA281A2, gain 50, supply 3.3 V: 50 x 4 mohm = **0.2 V/A**; 10 A = 2.0 V; 13.75 A = 2.75 V.
  Common mode -4 to 110 V. Output cannot exceed its 3.3 V supply.
- Voltage: 220k/10k, 0.1%: divide by 23; 60 V = 2.61 V, 65 V = 2.83 V, 9 V = 0.39 V. Loss at 60 V: 16 mW.
  Thevenin 9.6k with 100 nF at the mux input: time constant about 1 ms.
- Mux A (current): CH1 to CH13, a 2.5 V reference, ground, one board temperature sensor.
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
