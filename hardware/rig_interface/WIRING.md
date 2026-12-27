# Wiring table

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Codec numbers are PCM3060PW pins; board numbers are the 40-pin Pico header. Transformer pins: primary 1-2-3, secondary 4-5-6, dot at 1 and 4. The transformer pins (0.187 inch spacing) do not fit a 0.1 inch grid: solder short
wires to them.

## Power and ground

| From | To | Notes |
|---|---|---|
| Board pin 36 3V3(OUT) | codec 7 VDD; oscillator 8; 4.7k pull-ups R1, R2 | 0.1 uF + 10 uF at codec 7; 0.01 uF at oscillator 8-4 |
| Board pin 40 VBUS (5 V) | codec 24 VCC | 0.1 uF + 10 uF at codec 24; VCC limit 4.5 to 5.5 V |
| Board pin 38 GND | ground rail; codec 8 DGND, 16 SGND, 22 AGND2, 23 AGND1; oscillator 4 | join the codec grounds right under the adapter |
| Codec 21 VCOM | ground through 0.1 uF + 10 uF (+ lead on pin 21) | nothing else on this pin |

## Codec control

| From | To | Notes |
|---|---|---|
| Board pin 6 GP4 (I2C0 SDA) | codec 2 MD/SDA | R1 4.7k to 3V3 |
| Board pin 7 GP5 (I2C0 SCL) | codec 1 MC/SCL | R2 4.7k to 3V3 |
| Ground | codec 28 MODE | direct to ground selects I2C mode |
| Ground | codec 27 MS/ADR | I2C address 0x46 |
| Board pin 19 GP14 | codec 15 RST | internal pull-down holds reset until firmware drives high |

## Clocks and I2S (codec ADC is master, board is slave)

| From | To | Notes |
|---|---|---|
| Oscillator 5 OUT | codec 6 SCKI1 and codec 9 SCKI2 | short wire; oscillator pin 1 open |
| Board pin 14 GP10 | codec 5 BCK1 | codec drives |
| Board pin 15 GP11 | codec 4 LRCK1 | codec drives |
| Board pin 16 GP12 | codec 3 DOUT | record data to the board |
| Board pin 17 GP13 | codec 12 DIN | playback data to the codec |
| (none) | codec 10, 11, 13, 14, 17, 19 | leave open (DAC shares BCK1/LRCK1 by register; VOUT minus pins must be open) |

## Audio out to radio (T1, TY-141P)

| From | To | Notes |
|---|---|---|
| Codec 20 VOUTL+ | C1 10 uF (+ to codec) then T1 pin 1 | 4 Vp-p full scale |
| Ground | T1 pin 3 | T1 pin 2 open |
| T1 pin 4 | J1 tip, with R3 10k across T1 4-6 | radio audio input; pins 4, 6 float from board ground |
| T1 pin 6 | J1 sleeve | radio ground only; T1 pin 5 open |

## Audio in from radio (T2, TY-141P)

| From | To | Notes |
|---|---|---|
| J2 tip | T2 pin 1 | radio audio output |
| J2 sleeve | T2 pin 3 | radio ground only; T2 pin 2 open |
| T2 pin 4 | C2 4.7 uF (+ to codec) then codec 25 VINL | 3 Vp-p full scale; input 10 kohm |
| T2 pin 6 | ground | T2 pin 5 open |

## PTT (VO617A)

| From | To | Notes |
|---|---|---|
| Board pin 20 GP15 | R4 560 ohm then opto 1 (anode) | about 3.7 mA; R5 4.7k from GP15 to ground keeps PTT off in reset |
| Ground | opto 2 (cathode) |  |
| Opto 4 (collector) | J3 tip | radio PTT line; at most 80 V and 50 mA, positive with respect to ground |
| Opto 3 (emitter) | J3 sleeve | radio ground; never tie to board ground |

## Right channel, loopback only

| From | To | Notes |
|---|---|---|
| Codec 18 VOUTR+ | C3 4.7 uF (+ at codec 26), then codec 26 VINR | direct loopback |

Radio-side level: full scale at J1 is about 1.2 Vrms, far too much for a microphone jack. For a mic input add
47k in series with J1 tip and 470 ohm from tip to sleeve (about -40 dB), and start with playback low.
