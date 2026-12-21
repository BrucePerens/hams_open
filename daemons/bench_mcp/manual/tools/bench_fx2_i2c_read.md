---
title: bench_fx2_i2c_read
summary: FX2 bench board: I2C master: reads 1 to 32 bytes from an address, optionally after writing a register byte.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_i2c_read]
instrument: fx2
tier: read_config
verified: fixtures only
---

# bench_fx2_i2c_read

With `reg` it writes the register byte without a stop, then reads (repeated start).

## Arguments

<!-- arguments -->

Returns `addr`, `reg`, `data_hex` and `bytes`.

## Failure modes

* No acknowledge: the error names the address; check wiring, pull-ups and `bench_fx2_i2c_scan`.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"addr":80,"reg":16,"count":4}` returns `{"data_hex":"10111213"}` (simulated board).
