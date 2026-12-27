# CM6646 generalized ham-radio rig interface (KiCad, pcbnew API)

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

Status: first slice, **not fabricated, not reviewed by a second person**. Pure CAD; no hardware was touched.
See "What is done / what is left" at the end before ordering anything.

## Licence (open-hardware preface)

SPDX-License-Identifier: AGPL-3.0-or-later (full text in `LICENSE`).

This applies to everything in this directory: the generator scripts, the generated KiCad schematic, board,
netlist and BOM, and this documentation.  For hardware, "source code" means these files and the scripts that
produce them (`rig_design.py` is the design source; the `.kicad_*` files are generated from it and are
checked in so people without the scripts can open them).  Anyone who makes, sells or hosts boards or board
files derived from this design must offer the corresponding source under the same licence, including over a
network.  Third-party parts keep their own licences (KiCad libraries: CC-BY-SA-4.0 with the KiCad library
exception; C-Media datasheet data is used for pin tables and dimensions only and none of it is copied).
Freerouting (GPL-3.0) is used as a build-time tool only and is not distributed here.

## What it is

A USB sound-card + control interface for any transceiver, built around the C-Media **CM6646** (USB 2.0
high-speed audio codec, 2 DAC + 2 ADC channels, up to 192 kHz / 32 bit, embedded 8051).  100 x 90 mm, 4 layers.
Nothing is trimmed by hand: levels are set in software (the codec's gains) plus a pluggable resistor pad.

```
 USB Micro-B --> CM6646 ------ I2C master -----+--> SC16IS752 dual UART/GPIO (I2C 0x9A)
   (D+/D- 90R)    |  |  |  |                    |      UART A --> MAX3232E --> CAT header J12 (RS-232)
                  |  |  |  +-- GPIO0 PTT1 out   |      UART B --> 74LVC1G07/G17 --> CI-V jack J4
                  |  |  +----- GPIO1 AMP KEY out     GPIO0 AMP ENABLE out; GPIO1/2 key dit/dah in
                  |  +-------- GPIO2 CW key out      GPIO3..7 + reset --> kludge K2
                  |  +-- MIC1 <-- RX pad <-- rig audio out (J10)
                  |  +-- MIC2 <-- mic jack (J8, bias via 2.2k)
                  |  +-- HPR  --> TX pad --> rig audio in (J11)
                  +----- HPL  --> speaker/phones (J9)
```

## Connectors (all 3.5 mm unless noted; every one has TVS and/or series protection)

| Ref | Function | Notes |
|---|---|---|
| J1 | USB Micro-B | 0.1 uF + TVS on VBUS at the connector, polyfuse, shield to ground through 1 M // 4.7 nF. No ESD parts on D+/D- (appnote: not recommended) |
| J2 | PTT input (TS) | foot/hand switch to ground; 1k series, 100 nF, TVS; native GPIO4 |
| J3 | Key / paddle input (TRS) | straight key: tip+sleeve; paddle: tip = dit, ring = dah; 4.7k pull-ups, 1k series, 100 nF, TVS; read through the expander |
| J4 | Icom CI-V (TS) | tip = bus, sleeve = ground; 100R series + TVS; open-drain driver, Schmitt receiver |
| J5 | PTT output 1 (TS) | isolated PhotoMOS contact, polarity-free; tip and sleeve are the two contact terminals (not ground); bidirectional TVS across it |
| J6 | **Amp KEY output** (TS) | same circuit, per-transmission T/R key of the amplifier, native GPIO |
| J7 | CW key output (TS) | same circuit, rig KEY jack, native GPIO |
| J15 | **Amp ENABLE output** (TS) | same circuit, steady operate/standby level, behind the I2C expander |
| J8 | Microphone in (TRS) | tip = signal, bias from XMIC2_BIAS through 2.2k (datasheet R min), 1 uF coupling, TVS |
| J9 | Speaker / headphones out (TRS) | cap-less HPL driver through 33R (datasheet "cascade 33 ohm"); L on tip and ring |
| J10 | Rig RX audio in (TS) | TVS, 100R, **pad socket J14**, 1 uF, MIC1 (780 mVrms full scale at 0 dB mic gain) |
| J11 | Rig TX audio out (TS) | HPR, 33R, **pad socket J13**, 1 uF DC block, 100R, TVS (1.085 Vrms full scale into 10k) |
| J12 | CAT RS-232 (1x6 header) | TXD, RXD, RTS, CTS, GND; MAX3232E has +-15 kV ESD on the line pins. Wire to your rig's DE-9 / mini-DIN |
| K1, K2 | Kludge area (2x10 headers) | see below |

The PhotoMOS (CPC1017N class, 60 V / 100+ mA, ~3 mA LED drive from a 560R) replaces "opto + diode bridge":
it is isolated from the logic side and conducts either polarity.  Any 1-Form-A PhotoMOS in SOP-4 fits.

## CAT / UART decision: external I2C bridge (SC16IS752)

The CM6646 datasheet (E02-0072 v2.20, sections 5-6) lists **no UART**.  Its serial resources are one I2C
master, one I2C slave, one SPI master (shared with GPIO0-3), S/PDIF out and 7 GPIOs.  A software UART on the
8051 is possible in principle but ties up the CPU and the GPIOs that we need for keying, so it was rejected.
The design therefore uses the **CM6646 I2C master to drive an NXP SC16IS752** dual UART (TSSOP-28,
I2C address 0x9A (7-bit 0x4D, A1=A0 to ground), 14.7456 MHz crystal for exact baud rates up to 921.6 kbit/s):

* UART A -> MAX3232E -> CAT header J12 (TXD/RXD plus RTS/CTS; TTL taps on K2 for 3.3 V rigs)
* UART B -> CI-V (single-wire open-collector bus).  TX goes through a 74LVC1G07 (non-inverting open drain,
  5 V tolerant), RX comes back through a 10k + 74LVC1G17 Schmitt buffer, so the bus may sit at up to 5.5 V.
  The radio normally supplies the bus pull-up; R18 (4.7k to 3.3 V) is **DNP**, fit it only for bench use.
  The UART hears its own transmission (normal CI-V echo; the software must discard it).
* The same chip's GPIO0-7 are the "I2C GPIO expander" used for the non-real-time lines (below).

Firmware/host note: the host reaches the bridge through the CM6646 8051 (I2C master is an 8051 peripheral),
so the bridge needs firmware on the CM6646 (HID <-> I2C).  That firmware does not exist yet.

## GPIO allocation (final)

Hard-real-time keying outputs are on **native CM6646 GPIO that the on-chip 8051 can drive directly**, so the
firmware can take over lead/tail timing later without a respin.  Amp keying starts as *immediate* (asserts
and releases with rig PTT, host-driven over HID/GPIO) and moves to *delayed* (firmware-timed lead before
RF, tail after) when the 8051 is programmed.  Non-real-time lines are behind the expander.

| Line | Where | Pin | Direction |
|---|---|---|---|
| Rig PTT out | CM6646 GPIO0 | 3 | out (PhotoMOS U10) |
| **Amp KEY out** | CM6646 GPIO1 | 4 | out (PhotoMOS U11) |
| CW key out | CM6646 GPIO2 | 5 | out (PhotoMOS U12) |
| free | CM6646 GPIO3 | 6 | -> K1 |
| PTT in | CM6646 GPIO4 | 9 | in, 4.7k pull-up |
| Bridge IRQ# | CM6646 GPIO5 | 10 | in, 10k pull-up |
| free | CM6646 GPIO6 | 11 | -> K1 |
| **Amp ENABLE out** | SC16IS752 GPIO0 | 18 | out (PhotoMOS U13), latched level |
| Key dit / straight | SC16IS752 GPIO1 | 19 | in, 4.7k pull-up, 100 nF |
| Key dah | SC16IS752 GPIO2 | 20 | in, 4.7k pull-up, 100 nF |
| free x5 | SC16IS752 GPIO3-7 | 21, 25-28 | -> K2 ("B_IO3..7") |

GPIO0-3 are also the SPI master pins and GPIO0-5 are PWM LED outputs 1-6: the K1 header taps those nets,
so SPI or LED PWM can be wired from the kludge area (with the on-board use of that GPIO in mind).
The paddle inputs are polled over I2C (iambic keying is done by the host software, not the paddle lines'
timing).  Full generated tables: `pin_allocation_cm6646.md`, `pin_allocation_bridge.md`.

## Pluggable level pads (no trimpots)

`J13` (TX) and `J14` (RX) are 1x3 2.54 mm sockets: pin 1 = in, pin 2 = out, pin 3 = ground.  A pad module is
a small plug carrying a series resistor Rs (pin 1 to 2) and a shunt resistor Rp (pin 2 to 3): attenuation
= Rp / (Rs + Rp) (unloaded; the rig input shunts Rp).  Nothing plugged in = no audio (fail silent).

| Module | Rs | Rp | Loss |
|---|---|---|---|
| straight | 0R | open | 0 dB |
| -10 dB | 4.7k | 2.2k | 9.9 dB |
| -20 dB | 9.1k | 1.0k | 20.1 dB |
| -30 dB | 30k | 1.0k | 29.8 dB |

Use 1 % metal film.  Software then sets the last few dB (playback -60..+6 dB, ADC PGA -45..0 dB, mic boost
-15..+33 dB, ADC digital -16..+12 dB).  The ADC's real dynamic range is ~95 dB, so a fixed pad plus software
gain does not cost usable resolution.

## Band switching: deliberately not built

No BCD or band-voltage output.  The amplifier does its own RF frequency sensing, or receives band data over
CAT/CI-V passthrough; this interface carries no RF and the band-data standards are fragmented per
manufacturer.  Experimental provision only: a free native GPIO (GPIO3, K1) and the I2C bus (K1) are on the
kludge headers, plus five free expander lines (B_IO3..7, K2), so a BCD output (I2C GPIO expander) or a
band voltage (small DAC) can be added later without a respin.
**Pairing caveat:** a solid-state amplifier with band-specific filters must inhibit its output until it has
sensed the band; otherwise the first keying after a band change can run into the wrong filter.

## Kludge / prototyping area

K1 and K2 are 2x10 headers (2.54 mm), each pin labelled in silkscreen (`G0/SCLK` = GPIO0 / SPI clock, ...):
K1 = the chip's GPIO taps, I2C master and I2C slave buses, reset in/out, S/PDIF out, unused mic-1 bias,
+3V3_AUX, +5V, grounds, XROM; K2 = the five spare expander GPIOs, bridge reset, TTL taps of UART A and B,
+3V3D, +3V3_AUX and grounds.  The unused combo-jack pins (XMICJD, XSLEEVE, XRING2) are left unconnected on
purpose (sensitive analog nodes).  The chip's own LDO outputs are only 20-30 mA, so the board has its own
3.3 V LDO (U2, "+3V3_AUX") for the bridge, level logic and kludge power.

## Layout / stackup

* 4 layers: F.Cu signals, In1.Cu ground, In2.Cu power, B.Cu signals (appnote E07-0029).
* Stackup written into the file: 1.6 mm, outer prepreg 0.21 mm.  USB pair: 0.25 mm traces, 0.15 mm gap
  (about 90 ohm differential by IPC-2141 estimate; confirm with your fab's calculator), 0.15 mm neck at the
  0.35 mm-pitch chip pads, F.Cu over solid DGND, no vias, hand routed (`route_usb()` in `build_pcb.py`).
* In1: DGND plane (USB connector, LDO, bridge, logic, keying) with an AGND island (the codec, its
  decoupling and the audio jacks).  The island is joined to DGND in exactly one place by ferrite bead FB2
  (appnote Fig. 2), with a 0.1 uF stitching capacitor (C33) where the USB pair has to cross the split
  at the codec.  All CM6646 ground pins, including GNDHSRT and XTEST, and its decoupling are on AGND.
  `build_pcb.py` checks that every AGND/DGND pad sits over the right region.
* In2: +5V plane with a +3V3_AUX island.  The router may not use the two inner layers for signals.
* Bypass caps are placed automatically next to the pad they serve (>=10 uF bulk + 0.1 uF, 1-47 uF on VREF).
* One net class: 0.15 mm tracks, 0.127 mm clearance, 0.45/0.2 mm vias (4-layer fab class).  The appnote asks
  for >= 10 mil on audio nets; that is not possible at the 0.35 mm-pitch QFN pads and the audio nets are not
  yet widened away from the chip (remaining work).

## Regenerating

```
mkdir -p /tmp/rig && python3 build_pcb.py --out /tmp/rig/cm6646_rig_interface.kicad_pcb   # + .kicad_pro next to it
python3 route.py /tmp/rig/cm6646_rig_interface.kicad_pcb cm6646_rig_interface.kicad_pcb --freerouting <path> --passes 14
cp /tmp/rig/cm6646_rig_interface.kicad_pro .
python3 build_sch.py                                                      # schematic
python3 build_outputs.py                                                  # bom.csv, .net, pin tables
kicad-cli pcb drc cm6646_rig_interface.kicad_pcb -o drc.rpt
kicad-cli sch erc cm6646_rig_interface.kicad_sch -o erc.rpt
```

Everything derives from `rig_design.py`; change the design there.  Freerouting is not deterministic: a re-run
can leave a different handful of connections unrouted.

## Assumptions that must be checked before fabrication

* **Supply strapping.**  The datasheet has no typical-application schematic.  The connections of the
  internal regulators (XLDO_D3V3 -> VCC33, XLDO_D1V2 -> VCC12, BULK_1V8 -> XD1V8_VNEG, XLDO_D1V8 ->
  XA1V8_HPR/L), the flying-capacitor and filter-capacitor values are inferred from the pin descriptions.
  Get the C-Media reference schematic under NDA/support and compare.
* The exposed pad is assumed to be analog ground.
* The CM6646 footprint is hand built from datasheet section 9 (10-14-10-14 pin split); verify against the
  land-pattern drawing.
* Parts are suggestions (`bom.csv`); no stock or lifecycle check was done.

## Verification (2026-12-12)

* `pcbnew` Python module (KiCad 9.0.2) builds the board; `kicad-cli pcb drc` on the routed board
  (`reports/drc.rpt`): **0 clearance, short, edge, hole, courtyard or width errors; 3 unrouted connections**
  (listed below); 16 silkscreen warnings (kludge-label text touching header silk / refdes over pads) and one
  informational "footprint library `hams` not configured" (the CM6646 footprint is generated in the board).
* `kicad-cli sch erc` (`reports/erc.rpt`): connectivity is clean; the only messages are "symbol library
  not configured" (symbols are embedded), the same for the generated `hams` footprint, and one
  "power input not driven" (no PWR_FLAG symbols on the generated sheet).
* Renders: `renders/top.png`, `renders/bottom.png`, `renders/ground_plane_in1.png` (AGND island visible).
* Not done: SPICE/signal-integrity simulation, 3D/mechanical check against real jack parts, fab DFM check.

## Pinouts checked against datasheets (2026-12-27)

SC16IS752 TSSOP-28 (NXP rev 9.1; this corrected the I2C address from 0x90), MAX3232E (TI), AP2112K (Diodes),
74LVC1G07 and 74LVC1G17 DBV (TI) match `rig_design.py`.  **Not checked:** the CM6646 pinout and footprint (the
C-Media datasheet could not be downloaded this time; they rest on the first slice's reading of v2.20), the
CPC1017N (maker's site refused the request), jacks, crystal, TVS and USB connector.

## What is done / what is left

Done: complete parts list and netlist for every requested function (PTT in/out, amp KEY out, amp ENABLE out,
mic, speaker, rig RX/TX audio with pluggable pads, CAT RS-232, CI-V, CW key out, key/paddle in, protection on
every external I/O, kludge area); generated schematic, 4-layer board with stackup, hand-routed USB pair,
split ground plane, autorouted board (all but 3 connections), BOM, netlists, pin tables, this document.

Left (honest list):

1. **Three connections are unrouted** (the autorouter's best result): C20 (flying cap, CHPB_P) to CM6646 pin 19,
   R31 (HPL) to CM6646 pin 42, C28 (MIC2_BIAS) to pin 27.  Finish by hand in pcbnew (or move those parts) and
   re-run DRC.
2. Supply-strapping and capacitor values need confirming against the C-Media reference design (see above).
3. Audio-net width: the appnote wants >= 10 mil traces; the autorouter used 6 mil everywhere (0.075 mm at
   the QFN pads).  Widen the audio and power nets away from the chip by hand.  The USB pair impedance is only
   an IPC-2141 estimate; check with the fab stackup.
4. The pluggable pad *module* itself (a tiny PCB or perfboard with two resistors and a 3-pin plug) is
   described, not drawn.
5. Firmware: none.  The CM6646 8051 must be programmed (HID reports, GPIO keying, I2C bridge access, later
   timed amp keying); the USB descriptors/HID protocol are not defined here.
6. Optional improvements: audio isolation transformers for ground-loop breaking (CAT/CI-V and audio are
   ground-referenced to the interface today; only PTT/amp/CW outputs are isolated), a PWR_FLAG/ERC clean-up,
   mounting-hole and enclosure drawing, panel silkscreen for connector functions, a second review.
7. The schematic is a flat, label-connected sheet (one symbol per part on a grid), correct but not laid out
   as a readable functional drawing.
