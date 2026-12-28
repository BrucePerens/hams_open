// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only stand-in for MMDVM's hardware layer. See ../README.md.
#pragma once
#include <vector>

extern bool m_tx;

class CIO {
public:
  std::vector<q15_t> out;
  // Level 128 * 128 (half scale) is the firmware's default for every mode.
  void write(MMDVM_STATE, q15_t* samples, uint16_t length, const uint8_t* = 0) {
    m_tx = true;
    for (uint16_t i = 0; i < length; i++)
      out.push_back(q15_t((q31_t(samples[i]) * 16384) >> 15));
  }
  uint16_t getSpace() const { return 4000; }
  void setDecode(bool) {}
  void setADCDetection(bool) {}
};
