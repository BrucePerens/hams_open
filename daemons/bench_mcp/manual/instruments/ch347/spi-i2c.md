---
title: CH347 SPI and I2C
summary: SPI and I2C on the vendor USB interface in mode M1; where the protocol facts came from and what is verified.
see_also: [instruments/ch347/overview, instruments/ch347/protocol, instruments/ch347/limits]
tools: [bench_ch347_spi_transfer, bench_ch347_i2c_scan, bench_ch347_i2c_read, bench_ch347_i2c_write]
instrument: ch347
verified: measured on the unit (Waveshare USB TO UART/I2C/SPI/JTAG board, CH347T, switches in M1, bcdDevice 4.41), 2026-12-04
---

# CH347 SPI and I2C

Both need mode M1 (switch 1 OFF, switch 2 ON, USB 1a86:55db; unplug, set, replug). They talk to the vendor interface (interface 2, bulk endpoints 0x06 out and 0x86 in) through libusb in user space; there is no kernel module. In any other mode the tools answer with the operator instruction for M1. Do not use M2 (HID): this driver does not speak it.

SPI: configuration packet (command 0xC0, mode and divisor code), chip select (0xC1), write (0xC4, up to 507 bytes per packet), read (0xC3). I2C: one frame per transaction, `0xAA`, the stream, `0x00` (no length field): start (0x74), an OUT run (0x80 plus the byte count, the first byte the address with the R/W bit), IN runs (0xC0 plus count, the last byte not acknowledged), stop (0x75). The speed is set first with `0xAA`, `0x60` plus the code, `0x00` (20, 100, 400, 750 kHz; no answer). The answer is one acknowledge byte per byte sent (1 = acknowledged) followed by the bytes read.

Measured on the unit in M1 with nothing wired (2026-12-04): SPI reads `ff` bytes (floating MISO) and releases chip select; the I2C scan completes and finds nothing, and a read or write to an absent address is reported as not acknowledged. Not measured: the acknowledged answer and data bytes from a present I2C device, an SPI device, and the MOSI-to-MISO echo of full duplex (nothing was wired; the simulated chip in the tests covers the layout). Wire only to a bench target (a flash chip, an EEPROM, a sensor board), never to a radio. Set the 3.3 V / 5 V slide switch to the target's level first.
