---
title: bench_ch347_i2c_scan
summary: CH347 I2C master: lists the addresses 0x08 to 0x77 that acknowledge.
see_also: [instruments/ch347/spi-i2c, instruments/ch347/overview]
tools: [bench_ch347_i2c_scan]
instrument: ch347
tier: read_config
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M1, bcdDevice 4.41), 2026-12-04
---

# bench_ch347_i2c_scan

Writes each address with no data and records the acknowledge. I2C header pins: VCC SCL / GND SDA; the bus needs pull-ups. The I2C bytes are NOT verified on the unit: see the spi-i2c page.

## Arguments

<!-- arguments -->

Returns `addresses` (numbers), `addresses_hex` and `verified_on_hardware`.

## Failure modes

* The adapter is not in mode M1: the answer is the operator instruction (set switch 1 OFF and switch 2 ON, unplug and replug, call `bench_ch347_status`), not a bare error.
* Permission denied opening the USB device: install the udev rule (setup page) and replug.
* No answer from the chip: check the adapter's 3.3 V / 5 V switch and the wiring; never connect a radio.

## Example

`{}` returns `{"addresses_hex":["0x50"], ...}` (simulated device).

## What was measured

Measured on the unit with nothing wired: the scan completed and found no address (every address byte got the not-acknowledged answer). The acknowledged answer (a device present) was not measured; the simulated chip in the tests uses the same layout.
