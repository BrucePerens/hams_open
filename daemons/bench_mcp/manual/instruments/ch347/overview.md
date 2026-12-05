---
title: CH347 overview and mode table
summary: The four Waveshare modes M0 to M3 with DIP switch positions, USB product ids, functions and header pins, and the tools.
see_also: [instruments/ch347/setup, instruments/ch347/limits, concepts/safety-tiers]
tools: [bench_ch347_status, bench_ch347_uart_transact, bench_ch347_spi_transfer, bench_ch347_i2c_scan, bench_ch347_i2c_read, bench_ch347_i2c_write]
instrument: ch347
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M0, bcdDevice 4.41), 2026-12-04
---

# CH347 overview and mode table

The CH347 is a USB 2.0 high-speed bridge (VID 1a86). On the Waveshare board a red two-position DIP switch picks the mode; the chip reads it only at power-up, so the operator must unplug the USB cable, set the switch, and plug it in again (Waveshare wiki FAQ; there is no reset button). Source: the Waveshare wiki page USB_TO_UART/I2C/SPI/JTAG, which also prints this table on the board.

| Mode | Switch 1 | Switch 2 | USB id | What exists | Linux shows |
|---|---|---|---|---|---|
| M0 | OFF | OFF | 1a86:55da | UART0 and UART1 (two serial ports) | two `ttyACM*` |
| M1 | OFF | ON | 1a86:55db | UART1, I2C, SPI | one `ttyACM*` plus a vendor interface |
| M2 | ON | OFF | 1a86:55dc | UART1, I2C, SPI through HID | `hidraw*`, no serial port |
| M3 | ON | ON | 1a86:55dd | UART1, JTAG | one `ttyACM*` plus a vendor interface |

OFF is the switch position away from the printed ON mark. 1a86:55de is the CH347F chip (everything at once, no switch). UART speed is 1200 to 9 Mbit/s in M0, to 7.5 Mbit/s in the other modes. An onboard slide switch picks 3.3 V or 5 V logic for the headers: the operator sets it; no tool can read it.

Header pins as printed on the board:

| Header | Pins |
|---|---|
| UART0, UART1 (6 pin) | `VCC CTS RTS` / `GND TXD RXD` |
| I2C (4 pin) | `VCC SCL` / `GND SDA` |
| SPI (shares the 12 pin block) | `VCC SDO SCK CS1` / `GND SDI CS0 NC` |
| JTAG (shares the 12 pin block) | `VCC TDI TCK TRST` / `GND TDO TMS NC` |

Serial port numbering in the tools follows the kernel order: in M0 port 0 is the UART0 header and port 1 the UART1 header; in M1 and M3 port 0 is the UART1 header.

| Tool | Tier | Does |
|---|---|---|
| [bench_ch347_status](tools/bench_ch347_status) | read_only | finds the adapter, reports the mode from the product id, the serial ports, and for each function whether it exists or the instruction to give the operator; `need` asks about one function |
| [bench_ch347_uart_transact](tools/bench_ch347_uart_transact) | read_config | open a serial port at a baud rate, optionally send bytes, collect what arrives |
| [bench_ch347_spi_transfer](tools/bench_ch347_spi_transfer) | read_config | SPI: chip select, send, read (M1) |
| [bench_ch347_i2c_scan](tools/bench_ch347_i2c_scan), [_read](tools/bench_ch347_i2c_read), [_write](tools/bench_ch347_i2c_write) | read_config | I2C scan, read, write (M1; not verified on the unit) |

I2C and SPI (M1) are driven through libusb (see [SPI and I2C](instruments/ch347/spi-i2c)); JTAG (M3) is not. The Debian openocd (0.12.0) has no CH347 adapter, so JTAG needs a newer openocd. When a function is missing in the current mode the answer carries `operator_instruction`: relay it to the operator word for word, wait for them to say it is done, then call `bench_ch347_status` again (it re-reads the USB tree on every call).
