---
title: CH347 SPI and I2C
summary: SPI and I2C on the vendor USB interface in mode M1; where the protocol facts came from and what is verified.
see_also: [instruments/ch347/overview, instruments/ch347/protocol, instruments/ch347/limits]
tools: [bench_ch347_spi_transfer, bench_ch347_i2c_scan, bench_ch347_i2c_read, bench_ch347_i2c_write]
instrument: ch347
verified: fixtures only
---

# CH347 SPI and I2C

Both need mode M1 (switch 1 OFF, switch 2 ON, USB 1a86:55db; unplug, set, replug). They talk to the vendor interface (interface 2, bulk endpoints 0x06 out and 0x86 in) through libusb in user space; there is no kernel module. In any other mode the tools answer with the operator instruction for M1. Do not use M2 (HID): this driver does not speak it.

SPI: configuration packet (command 0xC0, mode and divisor code), chip select (0xC1), write (0xC4, up to 507 bytes per packet), read (0xC3). I2C: a stream (command 0xAA) of start, address and data bytes, in-bytes and stop, in the CH341-family style; speeds 20, 100, 400 and 750 kHz.

Verified: only against a simulated chip. The unit has not yet been run in M1, so the I2C acknowledge and data layout in particular are a best reading and are labelled `verified_on_hardware: false` by the scan tool. Wire only to a bench target (a flash chip, an EEPROM, a sensor board), never to a radio. Set the 3.3 V / 5 V slide switch to the target's level first.
