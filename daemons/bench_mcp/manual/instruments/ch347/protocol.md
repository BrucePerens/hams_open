---
title: CH347 protocol notes
summary: What the driver uses and where each fact came from.
see_also: [instruments/ch347/limits, concepts/extending/provenance]
instrument: ch347
verified: fixtures only
---

# CH347 protocol notes

The UARTs are CDC-ACM serial ports of the kernel's `cdc_acm` driver; the driver opens them with termios and no vendor protocol. The adapter is found in `/sys/bus/usb/devices` by `idVendor` 1a86 and `idProduct` 55da, 55db, 55dc, 55dd or 55de, and its ports are `tty/ttyACM*` under the device's interfaces.

| Fact | Source kind | Source |
|---|---|---|
| DIP switch positions, modes M0 to M3, header pins | other public documentation | Waveshare wiki, USB_TO_UART/I2C/SPI/JTAG |
| product ids per mode | observation and public documentation | 1a86:55da seen on the dev box in M0 (both switches OFF); 55db to 55de from WCH's and flashrom's device tables |
| Debian openocd 0.12.0 has no ch347 adapter | observation | the packaged binary and interface scripts were searched, 2026-12-04 |

| SPI command bytes and packet layout | other public documentation | the public description of flashrom 1.4.0's ch347_spi programmer (facts only; no code taken) |
| I2C stream bytes and the answer layout | other public documentation and observation | the MIT-licensed i2cy/CH347-HIDAPI library (facts only; no code), checked against the unit: the not-acknowledged answer `00` was observed |

Nothing was copied from vendor source, firmware or drivers.
