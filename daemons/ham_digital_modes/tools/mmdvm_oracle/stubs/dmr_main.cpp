// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVM's DMR simplex (DMO) transmitter. See ../README.md.
// mmdvm_dmr tx: "B <33 bytes hex>" lines on stdin -> CDMRDMOTX -> 24 kHz s16le samples on stdout.
#include "Globals.h"
#include <stdlib.h>
#include <string>
#include <iostream>

bool m_tx = false;
bool m_duplex = false;
CSerialPort serial;
CIO io;
static CDMRDMOTX dmrTX;

int main(int argc, char** argv) {
  if (argc != 2 || std::string(argv[1]) != "tx")
    return 2;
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
