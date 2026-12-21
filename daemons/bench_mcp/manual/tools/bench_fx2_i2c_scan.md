---
title: bench_fx2_i2c_scan
summary: FX2 bench board: I2C master: lists the 7-bit addresses 0x08 to 0x77 that acknowledge.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_i2c_scan]
instrument: fx2
tier: read_config
verified: fixtures only
---

# bench_fx2_i2c_scan

Writes each address with no data and records the acknowledge. The chip's I2C pins need pull-ups; the bus is 3.3 V.

## Arguments

<!-- arguments -->

Returns `addresses`, `addresses_hex` and `speed_khz`.

## Failure modes

* An empty list: no pull-ups, wrong wiring or nothing connected. A link error mid-scan is an error, never a short list.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{}` returns `{"addresses_hex":["0x50"],...}` (simulated board).
