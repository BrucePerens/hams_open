---
title: bench_fx2_i2c_write
summary: FX2 bench board: I2C master: writes 1 to 32 bytes to an address and stops.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_i2c_write]
instrument: fx2
tier: full
verified: fixtures only
---

# bench_fx2_i2c_write

WRITES whatever device is at the address; a register write can change a device's configuration or stored data. `dry_run` returns the plan and sends nothing.

## Arguments

<!-- arguments -->

Returns `addr`, `written_hex`, `bytes` and `acknowledged`.

## Failure modes

* No acknowledge: the error names the address. Nothing is driven by this tool beyond the I2C lines.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"addr":80,"data_hex":"20aabb"}` returns `{"acknowledged":true,...}` (simulated board).
