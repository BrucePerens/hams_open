---
title: FX2 bench overview
summary: What the bench board does, the pin numbering, the twelve tools with their tiers, and what the driver does not do.
see_also: [instruments/fx2/setup, instruments/fx2/limits, concepts/safety-tiers]
tools: [bench_fx2_info, bench_fx2_gpio_read, bench_fx2_gpio_write, bench_fx2_safe_state, bench_fx2_i2c_scan, bench_fx2_i2c_read, bench_fx2_i2c_write, bench_fx2_spi_transfer, bench_fx2_capture, bench_fx2_pulse, bench_fx2_frequency, bench_fx2_self_test]
instrument: fx2
verified: fixtures only
---

# FX2 bench overview

The board answers vendor requests on USB endpoint zero. Its GET_INFO record names its device type: 0x0002 is the bench image, 0x0001 the relay's station image, which this driver refuses before sending anything else.

Pins are numbered 0 to 7 for PA0..PA7 (the pins that can be outputs) and 8 to 15 for PB0..PB7 (inputs; PB0..PB7 are also the logic-capture channels). The I2C master uses the chip's own I2C pins.

| Tool | Tier | What |
|---|---|---|
| `bench_fx2_info` | read_only | identity and limits |
| `bench_fx2_gpio_read` | read_only | levels and outputs |
| `bench_fx2_frequency` | read_only | count edges on a pin |
| `bench_fx2_safe_state` | read_config | release every output, verify |
| `bench_fx2_i2c_scan`, `bench_fx2_i2c_read` | read_config | I2C reads |
| `bench_fx2_capture` | read_config | logic capture |
| `bench_fx2_self_test` | read_config | the board's own check |
| `bench_fx2_gpio_write`, `bench_fx2_pulse`, `bench_fx2_spi_transfer`, `bench_fx2_i2c_write` | full | drive pins or write a device; `dry_run` plans without sending |

Not built yet: the TTL serial bridge on the board's two UARTs, edge timing between two pins, a capture saved as a file, and the firmware image. See [limits](instruments/fx2/limits).
