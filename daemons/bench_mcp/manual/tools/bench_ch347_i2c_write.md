---
title: bench_ch347_i2c_write
summary: CH347 I2C master: write 1 to 30 bytes to a 7-bit address and report the acknowledge.
see_also: [instruments/ch347/spi-i2c, instruments/ch347/overview]
tools: [bench_ch347_i2c_write]
instrument: ch347
tier: read_config
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M1, bcdDevice 4.41), 2026-12-04
---

# bench_ch347_i2c_write

Writes `data_hex`. Only the not-acknowledged path is measured on the unit.

## Arguments

<!-- arguments -->

Returns `acknowledged` and `tx_bytes`.

## Failure modes

* The adapter is not in mode M1: the answer is the operator instruction (set switch 1 OFF and switch 2 ON, unplug and replug, call `bench_ch347_status`), not a bare error.
* Permission denied opening the USB device: install the udev rule (setup page) and replug.
* No answer from the chip: check the adapter's 3.3 V / 5 V switch and the wiring; never connect a radio.

## Example

`{"addr":80,"data_hex":"0011"}` returns `{"acknowledged":true,"tx_bytes":2}` (simulated).

## What was measured

Measured on the unit with nothing wired: an absent device gives `acknowledged: false`. A write to a present device was not measured.
