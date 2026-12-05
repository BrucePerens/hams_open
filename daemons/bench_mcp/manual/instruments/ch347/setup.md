---
title: CH347 setup
summary: Config entry, the udev rule that lets the bench user open the adapter, and the switch and level settings.
see_also: [instruments/ch347/overview, concepts/configuration]
instrument: ch347
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# CH347 setup

```json
{"instruments": {"ch347": {"driver": "ch347", "tier": "read_config"}}}
```

No other keys. `tier` read_only lists only `bench_ch347_status`; read_config adds the UART tool.

Permissions: the serial ports are `root:dialout` by default. Install `daemons/bench_mcp/ch347/70-ch347-bench.rules` as `/etc/udev/rules.d/70-ch347-bench.rules`, run `sudo udevadm control --reload`, and replug; the user must be in `plugdev`. Its header says what it does and how to remove it.

Before connecting anything: set the mode with the red DIP switch (see the [overview](instruments/ch347/overview) table) with the USB cable unplugged, and the 3.3 V / 5 V slide switch to the voltage of the target. Never connect a radio or any transmitter to these headers through this server.
