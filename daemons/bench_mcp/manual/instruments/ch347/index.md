---
title: CH347 USB adapter (Waveshare USB TO UART/I2C/SPI/JTAG)
summary: WCH CH347 adapter: two UARTs, or UART plus I2C and SPI, or UART plus JTAG, chosen by a DIP switch; how bench_mcp detects the mode and asks the operator to change it.
see_also: [instruments/ch347/overview, instruments/ch347/setup, instruments/ch347/operation]
instrument: ch347
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# CH347 USB adapter (Waveshare USB TO UART/I2C/SPI/JTAG)

`"driver": "ch347"`: the WCH CH347 chip, as on the Waveshare "USB TO UART/I2C/SPI/JTAG" board. The mode (which functions exist) is set by the red DIP switch before the board is powered, and shows as a different USB product id. Start with [overview](instruments/ch347/overview) for the mode table.

<!-- children -->
