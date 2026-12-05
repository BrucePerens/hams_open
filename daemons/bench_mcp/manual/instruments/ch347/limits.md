---
title: CH347 limits
summary: Ranges enforced, what is not driven, and the safety notes.
see_also: [instruments/ch347/setup]
instrument: ch347
verified: fixtures only
---

# CH347 limits

* Baud: 1200 to 4000000 from the standard termios list (the chip goes to 9 Mbit/s in M0; the kernel's standard rates are used). 8N1, no flow control.
* Read window 0 to 5000 ms; at most 65536 bytes sent or returned per call.
* Ports: 0, or 1 in M0 only. One adapter at a time (two plugged in is refused).
* The 3.3 V / 5 V level switch and the DIP switch are physical; nothing reads the level switch.
* The tools never key a transmitter and nothing here connects to a radio; the owner wires the target. Legal compliance of anything attached is the owner's.
* SPI: at most 4096 bytes sent and 65536 read per call. I2C: 7-bit addresses 8 to 119, at most 30 bytes per read or write.
* Not driven: JTAG, GPIO. Not verified: anything beyond what the `verified` lines of the pages say.
