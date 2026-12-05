---
title: CH347 troubleshooting
summary: Symptoms, causes and next actions.
see_also: [concepts/errors]
instrument: ch347
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# CH347 troubleshooting

| Symptom | Likely cause | Do |
|---|---|---|
| `no CH347 ... is on the USB bus` | not plugged in, or a hub problem | ask the operator to plug it in; check `bench_usb_topology` |
| port not "usable_by_this_user" or `not readable and writable` | the udev rule is not installed, or the user is not in plugdev | install the rule (see setup), replug |
| a function shows `available: false` | the DIP switch selects another mode | give the operator the `operator_instruction` text; then call `bench_ch347_status` again |
| switched but the mode did not change | the board was not unplugged: it reads the switch at power-up only | unplug, wait, plug in |
| `HID` mode (M2) and no serial port | M2 has no tty | use M0, M1 or M3 |
| `rx_bytes` 0 on a loopback | no jumper from TX to RX on that header, or wrong port or baud | check the jumper (TXD to RXD on the same header) |
