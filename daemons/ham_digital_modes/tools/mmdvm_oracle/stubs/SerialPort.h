// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only stand-in for MMDVM's hardware layer. See ../README.md.
#pragma once
// What the firmware sends its host, one line each: H header, D D-STAR voice frame, Y System Fusion frame, M DMR burst, P Project 25 data unit, N NXDN frame, E end of transmission, L signal lost.
#include <stdint.h>
#include <stdio.h>

class CSerialPort {
public:
  void line(char type, const uint8_t* data, unsigned length) {
    printf("%c ", type);
    for (unsigned i = 0; i < length; i++)
      printf("%02x", data[i]);
    printf("\n");
  }
  // Without the RSSI bytes the firmware may append.
  void writeDStarHeader(const uint8_t* header, uint8_t) { line('H', header, 41); }
  void writeDStarData(const uint8_t* data, uint8_t) { line('D', data, 12); }
  void writeDStarLost() { line('L', 0, 0); }
  void writeDStarEOT() { line('E', 0, 0); }
  // Without the leading flag byte.
  void writeYSFData(const uint8_t* data, uint8_t) { line('Y', data + 1, 120); }
  void writeYSFLost() { line('L', 0, 0); }
  // The control byte, then the burst.
  void writeDMRData(bool, const uint8_t* data, uint8_t) { line('M', data, 34); }
  void writeDMRLost(bool) { line('L', 0, 0); }
  // Without the leading flag byte.
  void writeP25Hdr(const uint8_t* data, uint16_t length) { line('P', data + 1, length - 1); }
  void writeP25Ldu(const uint8_t* data, uint16_t) { line('P', data + 1, 216); }
  void writeP25Lost() { line('L', 0, 0); }
  void writeNXDNData(const uint8_t* data, uint16_t) { line('N', data + 1, 48); }
  void writeNXDNLost() { line('L', 0, 0); }
};
