# Parts list

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Nothing has been ordered. "Checked" means its datasheet was read for this
design. Quantities are per unit, without spares.

| Part | Qty | Role | Checked |
|---|---|---|---|
| TI LM5069MM-1 | 13 | channel hot-swap controller | yes |
| TI CSD19536KTT (D2PAK) | 13 | channel MOSFET, 100 V, 175 C | yes |
| TI INA281A2 | 13 | current amplifier | yes |
| 4 mohm 1% 3 W four-terminal shunt | 13 | current sense | no |
| Pre-charge, channel 13: Yageo SQP10AJB-680R, ZXMP10A13FTA, BSS123, 12 V zener, resistors | 1 | converter feed | resistor and FET yes |
| Toshiba TLP172GM, four-pin screw connector, 2 ferrite bead pairs | 2 | switch outputs | no |
| Schurter SPT 0001.2516 fuse (5 x 20, ceramic, 16 A, 125 V DC) and two Keystone 3517 clips (15 A) | 13 | backup protection | fuse yes, clip from listings |
| Optional output fuse: two more clips, fuse sized to the load, or a wire link | 13 | load wiring | yes |
| Schottky 100 V 5 A | 13 | output clamp | no |
| 2N7002 | 26 | enable pair | no |
| Resistors: 69.8k, 24.3k (1/4 W), 10.0k, 100k, 4.02k, 1k, 1M; 220k and 10k 0.1% (16 pairs) | per channel | settings | - |
| Capacitors: 47 nF (timer), 47 nF 100 V (gate), 100 nF; VIN bypass 100 V | per channel | timer, ramp, filters | - |
| BSS123, 220 nF 100 V, 100k | 13 sets | slow-start branch | no |
| TI TCA9539, third | 1 | slow-start selects | yes |
| TI CD74HC4067 | 2 | 16:1 analog muxes | yes |
| 2.5 V reference (REF3025 class) | 1 | ADC correction | no |
| TI TMP1075DR | 8 | temperature sensors and trip | yes |
| 2N7002 and 10k pull-up | 1 | hardware over-temperature trip | - |
| TI TCA9539 | 2 | enables and power-good | yes |
| Espressif ESP32-S3-WROOM-1-N8 | 1 | controller | yes |
| WIZnet W5500 with 25 MHz crystal and 12.4k 1% | 1 | Ethernet | partly |
| RJ45 jack with magnetics (HR911105A class) | 1 | Ethernet | no |
| TI LM5164, 47 uH inductor, ripple network | 1 | 5 V supply | yes (inductor no) |
| 3.3 V LDO, 1 A | 1 | logic supply | no |
| Schottky 100 V 3 A | 3 | supply diode-OR | no |
| SMDJ60A TVS | 3 | bus surge | no |
| TI ISO1042 | 2 | battery CAN and unit link | yes |
| TI ISO1410 | 1 | RS-485 | yes |
| Microchip MCP2518FD with 40 MHz crystal | 1 | unit link controller | partly |
| Isolated 5 V to 5 V, 1 W converter | 3 | port supplies | no |
| PESD2CAN class TVS, common-mode chokes | 2 | CAN ports | no |
| SM712 TVS, resettable fuses | 1 set | RS-485 | no |
| Screw terminals, RJ45s, jumpers, DIP switch | as drawn | ports and address | no |
| Bus and output terminals rated for 50 A and 10 A | 3 + 13 | power | no |

## Price of one unit (2026-12-28)

USD, the unit price at the quantity one board uses, without spares, tax or shipping. Optional output fuses (about 6 USD of clips and 6 USD of fuses for all 13) are not included. Prices were read from
findchips.com distributor listings unless marked; "0 in stock" means that listing had none, so buying may cost more.
Part numbers here are candidates chosen for pricing, not all checked against a datasheet.

| Part | Qty | USD each | USD line | Price source |
|---|---|---|---|---|
| TI LM5069MM-1/NOPB | 13 | 2.96 | 38.48 | TME list, 0 in stock |
| TI CSD19536KTT | 13 | 3.91 | 50.83 | DigiKey (search listing) |
| Slow start: BSS123, 220 nF 100 V, 100k | 13 | 0.21 | 2.73 | estimate, not looked up |
| Slow start: third TCA9539 and capacitor | 1 | 1.78 | 1.78 | Newark |
| TI INA281A2IDBVR | 13 | 1.57 | 20.41 | TME list, 0 in stock |
| Vishay WSL36374L000FEA 4 mohm shunt | 13 | 0.53 | 6.89 | RS list, 0 in stock |
| Schurter 0001.2516 16 A 5 x 20 fuse | 13 | 0.46 | 5.98 | TME |
| Keystone 3517 fuse clip | 26 | 0.214 | 5.56 | TME |
| Diodes PDS5100-13 output clamp | 13 | 2.73 | 35.49 | Newark |
| 2N7002,215 | 26 | 0.11 | 2.86 | TME list |
| BZT52C11-7-F gate-clamp zener | 13 | 0.15 | 1.95 | Newark |
| 1N4148W-7-F | 13 | 0.19 | 2.47 | Newark |
| Chip resistors (1 %), all values | 221 | 0.03 | 6.63 | Newark |
| 0.1 % divider resistors | 32 | 0.07 | 2.24 | Newark |
| Ceramic capacitors (timer, ramp, filter) | 42 | 0.06 | 2.52 | TME, Newark |
| 100 V 2.2 uF bypass capacitors | 16 | 0.37 | 5.92 | TME |
| TI CD74HC4067M96 | 2 | 0.64 | 1.28 | TME |
| TI REF3025AIDBZR | 1 | 1.20 | 1.20 | TME list |
| TI TMP1075DR | 8 | 0.42 | 3.36 | TME list, 0 in stock |
| Temperature trip 2N7002, resistor, 8 x 100 nF | 1 | 0.62 | 0.62 | estimate, not looked up |
| TI TCA9539PWR | 2 | 1.72 | 3.44 | Newark |
| ESP32-S3-WROOM-1-N8 | 1 | 5.29 | 5.29 | TME |
| WIZnet W5500 | 1 | 3.28 | 3.28 | TME |
| 25 MHz and 40 MHz crystals | 2 | 0.52 | 1.04 | Newark |
| HR911105A jack | 1 | 1.73 | 1.73 | LCSC |
| TI LM5164DDAR | 1 | 4.08 | 4.08 | TME list, 0 in stock |
| Bourns SRR1260-470M | 1 | 1.17 | 1.17 | Newark |
| AP2114H-3.3TRG1 LDO | 1 | 0.50 | 0.50 | estimate, not looked up |
| Diodes B3100-13-F | 3 | 1.41 | 4.23 | Newark |
| Littelfuse SMDJ60A | 3 | 1.86 | 5.58 | Newark |
| TI ISO1042BDWR | 2 | 4.54 | 9.08 | DigiKey (search snippet) |
| TI ISO1410DWR | 1 | 6.00 | 6.00 | estimate, not looked up |
| Microchip MCP2518FDT-H/SL | 1 | 2.50 | 2.50 | estimate, not looked up |
| B0505S-1WR3 isolated 5 V | 3 | 0.65 | 1.95 | LCSC (YLPTEC copy) |
| PESD2CAN TVS and ACT45B choke, per CAN port | 2 | 1.50 | 3.00 | estimate, not looked up |
| Littelfuse SM712-02HTG | 1 | 0.58 | 0.58 | TME list |
| Bourns MF-MSMF010-2 | 2 | 0.46 | 0.92 | Newark |
| RJ45 jacks, plain | 4 | 0.64 | 2.56 | TME |
| Screw terminals, outputs and ports | 20 | 1.20 | 24.00 | estimate, not looked up |
| Keystone 8196 bus terminals | 6 | 1.13 | 6.78 | Newark |
| DIP switch, jumpers, misc. | 1 | 3.00 | 3.00 | estimate, not looked up |
| Yageo SQP10AJB-680R pre-charge resistor | 1 | 0.60 | 0.60 | estimate, not looked up |
| Diodes ZXMP10A13FTA | 1 | 0.54 | 0.54 | DigiKey (search listing) |
| Pre-charge drive: BSS123, zener, three resistors | 1 | 0.34 | 0.34 | estimate, not looked up |
| Toshiba TLP172GM | 2 | 2.23 | 4.46 | DigiKey (search listing, single) |
| Switch connector, LED resistors, ferrite beads | 1 | 1.26 | 1.26 | estimate, not looked up |
| **Total, parts only** | | | **297.11** | of which estimates 44.55 |

The alternative IPB017N10N5LF (7.90 USD, Newark) would add about 52 USD. The 47 nF gate capacitor must be a 100 V
part; the capacitor prices above include a 50 V one, a difference of cents.

Not in the total: the circuit board, assembly, enclosure, heatsinking, spares, and the optional DC-DC converter
(Victron Orion-Tr 48/48-6A, listed at 111.90 USD by The Solar Store and 123.40 EUR with VAT by Offgridtec).
