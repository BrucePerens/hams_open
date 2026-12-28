# Rig interface breadboard

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

A first breadboard of the Hams.com rig interface (proposal: `hams_com/docs/proposals/HAMS_RIG_INTERFACE_PRODUCT.md`).
Licence: AGPL-3.0-or-later. **Design on paper only: nothing has been bought, built, wired, powered or measured.**
Agents design; Bruce buys, builds and operates any transmitter.

- [WIRING.md](WIRING.md): pin-by-pin wiring.
- [PARTS.md](PARTS.md): what to buy.
- [FIRMWARE.md](FIRMWARE.md): firmware plan (no firmware is written yet).
- [BRINGUP.md](BRINGUP.md): tests and pass criteria.

```
 computer --USB-C--> RP2350 board --I2S, I2C, reset--> PCM3060 <-- 24.576 MHz oscillator
                          |                            |      |
                          GPIO                     VOUTL+    VINL
                          |                            |      |
                        VO617A opto                 T1 10k:10k  T2 10k:10k
                          |                            |      |
                     radio PTT/ground          radio audio in  radio audio out
```

## Defaults chosen here (proposal section 9; all reversible)

| Decision | Default | Why |
|---|---|---|
| Microcontroller | RP2350 (Pimoroni Pico Plus 2) | USB-C and the Pico pinout; a Pico 2 (micro-USB) drops in with the same wiring |
| Audio isolation | one 10k:10k transformer each way | the PCM3060 wants at least 5 kohm AC-coupled load, so a 600 ohm transformer is not driven directly |
| PTT isolation | VO617A phototransistor | PTT lines that sink a few mA; not for amplifier relays |
| USB isolation | none on the breadboard | decide before the first board |
| Channels wired | left only, each way | one radio; the right channel is used in the direct loopback test |
| CAT / CI-V | not wired | the CDC port exists in firmware; level shifting is a schematic-stage item |

The breadboard has no forward/reflected power sensing, cable ID or ESD protection, so do not connect it to a radio
you cannot afford to lose until BRINGUP steps 1 to 6 pass.

## What is verified and what is not

Checked against the maker's document (2026-12-27): PCM3060 pins, modes, registers, levels and load limits (TI
SLAS533B); Pico 2 header pin names (Raspberry Pi datasheet); VO617A and PC817 pinout; TY-141P pinout and
response (Triad); ACHL oscillator pins (Abracon).

**Not verified:** that the Pico Plus 2 header matches the Pico 2 (Pimoroni's statement only; check its silkscreen);
that the Adafruit 1208 adapter numbers match the chip (check pin 1 with a meter); every price marked as an estimate
and every stock level; all second sources marked unverified; the firmware approach (UAC2 24-bit on TinyUSB, PIO I2S
slave); the pass thresholds, which are engineering guesses; behaviour near RF.
