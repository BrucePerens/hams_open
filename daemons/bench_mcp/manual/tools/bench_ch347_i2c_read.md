---
title: bench_ch347_i2c_read
summary: CH347 I2C master: read 1 to 30 bytes from a 7-bit address, optionally after writing a register pointer.
see_also: [instruments/ch347/spi-i2c, instruments/ch347/overview]
tools: [bench_ch347_i2c_read]
instrument: ch347
tier: read_config
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M1, bcdDevice 4.41), 2026-12-04
---

# bench_ch347_i2c_read

Optionally writes `reg_hex` (at most 4 bytes), then reads `n` bytes. Only the not-acknowledged path is measured on the unit.

## Arguments

<!-- arguments -->

Returns `acknowledged`, `rx_hex`, `rx_bytes`. An address that does not acknowledge gives `acknowledged: false`, not an error.

## Failure modes

* The adapter is not in mode M1: the answer is the operator instruction (set switch 1 OFF and switch 2 ON, unplug and replug, call `bench_ch347_status`), not a bare error.
* Permission denied opening the USB device: install the udev rule (setup page) and replug.
* No answer from the chip: check the adapter's 3.3 V / 5 V switch and the wiring; never connect a radio.

## Example

`{"addr":80,"n":4,"reg_hex":"00"}` returns `{"acknowledged":true,"rx_hex":"00010203"}` (simulated).

## What was measured

Measured on the unit with nothing wired: an absent device gives `acknowledged: false`. A read from a present device was not measured.
