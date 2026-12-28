// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVM's DMR simplex (DMO) modem. See ../README.md.
// mmdvm_dmr rx: 24 kHz s16le discriminator samples on stdin -> MMDVM's CDMRDMORX (colour code 1) -> the host lines on stdout.
// mmdvm_dmr tx: "B <33 bytes hex>" lines on stdin -> CDMRDMOTX -> 24 kHz s16le samples on stdout.
#include "Globals.h"
#include "rx_filters.h"
#include <stdlib.h>
#include <string>
#include <iostream>

bool m_tx = false;
bool m_duplex = false;
CSerialPort serial;
CIO io;
static CDMRDMOTX dmrTX;
static CDMRDMORX dmrRX;

static void rx() {
  static q15_t state[RRC_0_2_FILTER_LEN];
  arm_fir_instance_q15 filter = {RRC_0_2_FILTER_LEN, state, RRC_0_2_FILTER};
  q15_t in[2], out[2];
  uint16_t rssi[2] = {0, 0};
  dmrRX.setColorCode(1);
  while (fread(in, sizeof(q15_t), 2, stdin) == 2) {
    for (q15_t& s : in)
      s = sat15(-q31_t(s));
    arm_fir_fast_q15(&filter, in, out, 2);
    dmrRX.samples(out, rssi, 2);
  }
}

int main(int argc, char** argv) {
  if (argc != 2)
    return 2;
  if (std::string(argv[1]) == "rx") {
    rx();
    return 0;
  }
  std::string line;
  while (std::getline(std::cin, line)) {
    uint8_t data[34] = {0};
    uint16_t n = 1;
    for (size_t i = 2; i + 1 < line.size() && n < sizeof(data); i += 2)
      data[n++] = uint8_t(strtoul(line.substr(i, 2).c_str(), 0, 16));
    if (dmrTX.writeData(data, n) != 0)
      return 1;
    for (int idle = 0; idle < 3;) {
      size_t before = io.out.size();
      dmrTX.process();
      idle = io.out.size() == before ? idle + 1 : 0;
    }
  }
  // Undo the inversion of the firmware's baseband, as the host's default TXInvert does.
  for (q15_t& s : io.out)
    s = sat15(-q31_t(s));
  fwrite(io.out.data(), sizeof(q15_t), io.out.size(), stdout);
  return 0;
}
