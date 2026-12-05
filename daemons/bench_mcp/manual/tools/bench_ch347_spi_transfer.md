---
title: bench_ch347_spi_transfer
summary: CH347 SPI master: chip select low, send bytes, read bytes, chip select high.
see_also: [instruments/ch347/spi-i2c, instruments/ch347/overview]
tools: [bench_ch347_spi_transfer]
instrument: ch347
tier: read_config
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M1, bcdDevice 4.41), 2026-12-04
---

# bench_ch347_spi_transfer

Configures the SPI engine (mode, clock divisor), asserts chip select, writes `tx_hex`, reads `rx_len` bytes and releases chip select, also after an error. Header pins: VCC SDO SCK CS1 / GND SDI CS0 NC.

## Arguments

<!-- arguments -->

`full_duplex: true` clocks `tx_hex` out and returns one received byte per byte sent (give no `rx_len`); with MOSI jumpered to MISO the bytes come back. An unknown argument name is refused (not ignored), and a call with neither `tx_hex` nor `rx_len` is refused.

Returns `tx_bytes`, `rx_bytes`, `rx_hex`, `cs`, `mode`, `clock_div`. `clock_div` is a divisor code 0 to 7 (higher is slower); the actual clock is not read back.

## Failure modes

* The adapter is not in mode M1: the answer is the operator instruction (set switch 1 OFF and switch 2 ON, unplug and replug, call `bench_ch347_status`), not a bare error.
* Permission denied opening the USB device: install the udev rule (setup page) and replug.
* No answer from the chip: check the adapter's 3.3 V / 5 V switch and the wiring; never connect a radio.

## Example

`{"tx_hex":"9f","rx_len":3}` against a flash chip returns `{"rx_hex":"ef4017", ...}` (simulated chip in the tests).

## What was measured

Measured on the unit with nothing wired: `tx_hex` 9f with `rx_len` 3 returned `ffffff` (MISO floating high), and a full-duplex transfer of four bytes returned four bytes; chip select returned high. The echo of MOSI on MISO was not measured (no jumper), and no SPI device was attached.
