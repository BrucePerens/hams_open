---
title: bench_fx2_spi_transfer
summary: FX2 bench board: Bit-banged SPI master on chosen pins: sends 1 to 32 bytes and returns what was clocked in.
see_also: [instruments/fx2/overview, instruments/fx2/limits]
tools: [bench_fx2_spi_transfer]
instrument: fx2
tier: full
verified: fixtures only
---

# bench_fx2_spi_transfer

DRIVES three pins (sck, mosi, cs) as outputs with the maximum on-time from the config and reads one input (miso); every output is released and verified afterwards. `dry_run` returns the plan and sends nothing.

## Arguments

<!-- arguments -->

Returns `tx_hex`, `rx_hex`, `bytes`, `mode` and `half_period_us`.

## Failure modes

* Duplicate pins, reserved pins, a pin that is not drivable, mode above 3: refused before any request.
* The board is not the bench image: the answer says so and nothing else was sent.

## Example

`{"sck":0,"mosi":1,"miso":9,"cs":2,"data_hex":"9f0055"}` returns `{"rx_hex":"60ffaa"}` (simulated board, which inverts each byte).
