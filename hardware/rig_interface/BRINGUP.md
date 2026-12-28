# Bring-up tests

This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, and schematics can not be copyrighted, this license does not limit in any way the construction of an actual hardware device.

SPDX-License-Identifier: AGPL-3.0-or-later

Bruce (or whoever has hands) runs these in order; stop at the first failure. Record the value with each result.
Signals are generated and analysed on the computer through the device itself unless a meter or scope is named
(bench_mcp where it has the instrument). Thresholds are first guesses for a breadboard, not datasheet figures.

| # | Test | Method | Pass |
|---|---|---|---|
| 1 | Unpowered wiring | meter | no short between 5 V, 3V3 and ground; J1, J2, J3 sleeves open to board ground |
| 2 | Supplies | meter at the codec | VCC 4.5 to 5.5 V, VDD 3.0 to 3.6 V, VCOM about half VCC; nothing warm |
| 3 | Clocks | scope | SCKI 24.576 MHz; after codec start LRCK 48.000 kHz, BCK 3.072 MHz |
| 4 | USB | host listing on Linux, Windows, macOS | audio, serial, HID and vendor interfaces with stock drivers; `GET_INFO` reads back |
| 5 | Direct loopback (right channel) | 1 kHz at -3 dBFS | THD+N at or below -80 dB; response within 0.5 dB, 20 Hz to 20 kHz; idle noise at or below -85 dBFS |
| 6 | Isolated loopback (left channel, J1 patched to J2) | 1 kHz at -6 dBFS; sweep | response within 3 dB, 200 Hz to 15 kHz; THD at or below 1% from 275 Hz to 3.5 kHz; no clipping |
| 7 | PTT paths | DTR/RTS, HID, vendor; meter or scope on J3 with a test pull-up | each keys and releases; off during reset, boot and flashing |
| 8 | PTT time-out | set 10 s, hold the request | releases at 10 s within 0.1 s while the host still asserts; status says why; stays off until released and re-keyed |
| 9 | PTT loss of host | kill the program (heartbeat session), suspend, unplug | released within the heartbeat lapse; within 100 ms on suspend; at once on unplug |
| 10 | Receive on a radio | J2 from the radio | audio decodes in ordinary software |
| 11 | First RF test | radio into a dummy load at 5 W or less, J1 and J3 connected, 60 s transmissions | no USB drop-out or reset, no false keying, PTT releases, transmitted audio clean on a monitor receiver |

Test 11 keys a real transmitter: only the licensed station owner does it, into a dummy load.
