# Parts list

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

No prices or stock were looked up and nothing has been ordered. "Checked" means its datasheet was read for this
design. Quantities are per unit, without spares.

| Part | Qty | Role | Checked |
|---|---|---|---|
| TI LM5069MM-1 | 13 | channel hot-swap controller | yes |
| TI CSD19536KTT | 13 | channel MOSFET, 100 V | yes |
| TI INA281A2 | 13 | current amplifier | yes |
| 4 mohm 1% 3 W four-terminal shunt | 13 | current sense | no |
| 15 A fuse, 58 V DC or more, and holder | 13 | backup protection | no |
| Schottky 100 V 5 A | 13 | output clamp | no |
| 2N7002 | 26 | enable pair | no |
| Resistors: 30.1k, 24.3k (1/4 W), 10.0k, 100k, 4.02k, 1k, 1M; 220k and 10k 0.1% (16 pairs) | per channel | settings | - |
| Capacitors: 0.22 uF, 47 nF, 100 nF; VIN bypass 100 V | per channel | timer, ramp, filters | - |
| TI CD74HC4067 | 2 | 16:1 analog muxes | yes |
| 2.5 V reference (REF3025 class) | 1 | ADC correction | no |
| Temperature sensor, analog | 1 | board temperature | no |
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
