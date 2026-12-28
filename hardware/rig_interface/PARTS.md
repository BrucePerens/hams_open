# Parts list

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Prices are US dollars unless marked; "est." means an estimate that was not checked. Distributor sites refuse
automated requests, so DigiKey and Mouser entries are part numbers to search for, with stock unchecked.
Nothing has been ordered.

| Part number | Qty | Supplier | Price each | Second source | Role (WIRING) |
|---|---|---|---|---|---|
| Pimoroni PIM724 (Pico Plus 2) | 1 | https://shop.pimoroni.com/products/pimoroni-pico-plus-2 | GBP 10.75 | Raspberry Pi Pico 2 (SC1631), est. 5; micro-USB | board |
| TI PCM3060PWR | 2 (one spare) | DigiKey or Mouser, search PCM3060PWR | est. 5 | PCM3060PW (tube), same die and pinout | codec |
| Adafruit 1208, TSSOP-28 adapter, 3-pack | 1 | https://www.adafruit.com/product/1208 | 4.95 | any TSSOP-28 0.65 mm to DIP adapter (unverified) | codec carrier |
| Abracon ACHL-24.576MHZ-EK | 1 | DigiKey or Mouser | est. 3 | another 24.576 MHz 3.3 V half-size DIP oscillator (none verified) | oscillator |
| Triad TY-141P | 2 | DigiKey or Mouser | est. 10 | none verified | T1, T2 |
| Vishay VO617A-3 | 2 (one spare) | DigiKey or Mouser | est. 0.50 | Sharp PC817 (same pinout) | PTT opto |
| Adafruit 239, 830-point breadboard | 1 | https://www.adafruit.com/product/239 | 5.95 | any solderless breadboard | all |
| Adafruit 2791, 3.5 mm jack with terminals | 3 | https://www.adafruit.com/product/2791 | 2.50 | any 3.5 mm breakout | J1, J2, J3 |
| Resistors 1/4 W 1%: 4.7k (x3), 560, 10k, 47k, 470 | 1 each, spares | any | est. 2 total | any | R1-R5, mic pad |
| Ceramic 0.1 uF (x3), 0.01 uF (x1) | 4 | any | est. 1 total | any | decoupling |
| Electrolytic 10 uF 16 V (x4), 4.7 uF 16 V (x2) | 6 | any | est. 2 total | any | decoupling, C1-C3 |
| 0.1 inch male header strip | 1 | any | est. 1 | any | board and adapter pins |
| Jumper wire kit; USB-C data cable | 1 each | any | est. 10 total | any | wiring, host |

Also needed and assumed on hand: fine-tip soldering iron and flux (the codec is 0.65 mm pitch), a meter, a 50 ohm
dummy load rated for the test power, and a radio. Each WIRING part appears above.
