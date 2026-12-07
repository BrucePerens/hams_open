---
title: CH347 operation
summary: The order of calls and what to do when the mode lacks a function.
see_also: [instruments/ch347/setup]
tools: [bench_ch347_status, bench_ch347_uart_transact]
instrument: ch347
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# CH347 operation

1. `bench_ch347_status` (add `need: "uart"`, `"uart2"`, `"i2c"`, `"spi"` or `"jtag"` for the function you are about to use). Read `mode`, `dip_switch` and the ports.
2. If `need.ready` is false (or a function shows `available: false`), tell the operator the `operator_instruction` text: unplug, set the DIP switch, plug in again. When they confirm, call `bench_ch347_status` again; the mode is read from the USB product id each time. Do not retry the function tool before that.
3. `bench_ch347_uart_transact` with `port`, `baud`, optional `data_hex` and `read_ms`. With a TX-to-RX jumper on one header the bytes sent come back in `rx_hex`.

Calls to one adapter are serialized by the server.
