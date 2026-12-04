---
title: bench_ch347_uart_transact
summary: CH347 UART: open a serial port at a baud rate, optionally send bytes, collect what arrives for a time.
see_also: [instruments/ch347/overview, instruments/ch347/limits]
tools: [bench_ch347_uart_transact]
instrument: ch347
tier: read_config
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# bench_ch347_uart_transact

Opens the adapter's serial port (8N1, no flow control), sends `data_hex` if given, reads for `read_ms`, closes. The port is locked while open.

## Arguments

<!-- arguments -->

`port` is 0 or 1 in kernel order: in M0 the UART0 and UART1 headers, in M1 and M3 only port 0, the UART1 header. A port the current mode lacks returns the operator instruction for M0.

## Returns

`device`, `port`, `baud`, `tx_bytes`, `rx_bytes`, `rx_hex`, `rx_text` (lossy UTF-8).

## Failure modes

* Port missing in this mode: the answer says which DIP switch positions to set and to call `bench_ch347_status` afterwards.
* Not readable and writable: install the udev rule (setup page).
* Baud not in the standard list, `read_ms` over 5000, bad hex: refused before the port is opened.

## Example

TXD jumpered to RXD on UART0: `{"data_hex":"48690d","baud":9600}` returns `{"tx_bytes":3,"rx_bytes":3,"rx_hex":"48690d", ...}`.

## What was measured

On the unit in M0: both ports opened at 115200 baud, 5 bytes written to each, no error. No loopback was run (TXD was not jumpered to RXD, so `rx_bytes` was 0); the receive path is tested only against a pty.
