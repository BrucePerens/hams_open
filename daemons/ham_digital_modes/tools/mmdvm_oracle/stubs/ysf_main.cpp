// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVM's System Fusion modem. See ../README.md.
// mmdvm_ysf rx: 24 kHz s16le discriminator samples on stdin -> MMDVM's CYSFRX -> the host lines on stdout.
// mmdvm_ysf tx: "Y <120 bytes hex>" lines on stdin (at most 30) -> CYSFTX -> samples on stdout.
#include "Globals.h"
#include "rx_filters.h"
#include <stdlib.h>
#include <string>
#include <iostream>

bool m_tx = false;
bool m_duplex = false;
CSerialPort serial;
CIO io;
static CYSFRX ysfRX;
static CYSFTX ysfTX;

static void rx() {
  static q15_t state[RRC_0_2_FILTER_LEN];
  arm_fir_instance_q15 filter = {RRC_0_2_FILTER_LEN, state, RRC_0_2_FILTER};
  q15_t in[2], out[2];
  uint16_t rssi[2] = {0, 0};
  while (fread(in, sizeof(q15_t), 2, stdin) == 2) {
    for (q15_t& s : in)
      s = sat15(-q31_t(s));
    arm_fir_fast_q15(&filter, in, out, 2);
    ysfRX.samples(out, rssi, 2);
  }
}

static void tx() {
  std::string line;
  while (std::getline(std::cin, line)) {
    uint8_t data[121] = {0};
    uint16_t n = 1;
    for (size_t i = 2; i + 1 < line.size() && n < sizeof(data); i += 2)
      data[n++] = uint8_t(strtoul(line.substr(i, 2).c_str(), 0, 16));
    if (ysfTX.writeData(data, n) != 0)
      exit(1);
  }
  // Duplex, with the shortest hang time: silence after the last frame, which flushes the transmit filter.
  m_duplex = true;
  ysfTX.setParams(false, 1);
  for (int idle = 0; idle < 3;) {
    size_t before = io.out.size();
    ysfTX.process();
    idle = io.out.size() == before ? idle + 1 : 0;
  }
  for (q15_t& s : io.out)
    s = sat15(-q31_t(s));
  fwrite(io.out.data(), sizeof(q15_t), io.out.size(), stdout);
}

int main(int argc, char** argv) {
  if (argc != 2)
    return 2;
  std::string(argv[1]) == "tx" ? tx() : rx();
  return 0;
}
