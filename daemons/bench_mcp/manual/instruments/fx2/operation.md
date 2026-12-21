---
title: FX2 bench operation
summary: The order of calls and the safety pattern every driving tool follows.
see_also: [instruments/fx2/setup, instruments/fx2/limits]
tools: [bench_fx2_info, bench_fx2_gpio_write, bench_fx2_safe_state]
instrument: fx2
verified: fixtures only
---

# FX2 bench operation

1. `bench_fx2_info`: confirm the board is the bench image and see which pins can be driven.
2. Reads first: `bench_fx2_gpio_read`, `bench_fx2_i2c_scan`, `bench_fx2_capture`.
3. Before driving anything, `dry_run: true` on the tool shows the plan.
4. Driving tools declare each output's maximum on-time to the board, drive, keep the heartbeat alive by reading the pins, then release every output and read back that none is enabled. If that readback fails the error says SAFE STATE NOT CONFIRMED: unplug the board.
5. `bench_fx2_safe_state` at any time, and first after any error.

Calls to one board are serialised by the server. Two boards need `instrument` to choose.
