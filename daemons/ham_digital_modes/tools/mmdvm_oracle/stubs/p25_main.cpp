// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVM's Project 25 modem. See ../README.md.
// mmdvm_p25 rx: 24 kHz s16le discriminator samples on stdin -> MMDVM's CP25RX -> the host lines on stdout.
// mmdvm_p25 tx: "P <unit hex>" lines on stdin (under 4000 bytes) -> CP25TX -> samples on stdout.
#include "Globals.h"
#include "rx_filters.h"
#include <stdlib.h>
#include <string>
#include <iostream>

bool m_tx = false;
bool m_duplex = false;
CSerialPort serial;
CIO io;
static CP25RX p25RX;
static CP25TX p25TX;

static void rx() {
  static q15_t state[BOXCAR5_FILTER_LEN];
  arm_fir_instance_q15 filter = {BOXCAR5_FILTER_LEN, state, BOXCAR5_FILTER};
  q15_t in[2], out[2];
  uint16_t rssi[2] = {0, 0};
  while (fread(in, sizeof(q15_t), 2, stdin) == 2) {
    for (q15_t& s : in)
      s = sat15(-q31_t(s));
    arm_fir_fast_q15(&filter, in, out, 2);
    p25RX.samples(out, rssi, 2);
  }
}

static void tx() {
  std::string line;
  while (std::getline(std::cin, line)) {
    uint8_t data[217] = {0};
    uint16_t n = 1;
    for (size_t i = 2; i + 1 < line.size() && n < sizeof(data); i += 2)
      data[n++] = uint8_t(strtoul(line.substr(i, 2).c_str(), 0, 16));
    if (p25TX.writeData(data, n) != 0)
      exit(1);
  }
  // All units are queued (at most TX_BUFFER_LEN bytes). Duplex with the shortest hang time: silence after the last
  // unit, which flushes the transmit filters.
  m_duplex = true;
  p25TX.setParams(1);
  for (int idle = 0; idle < 3;) {
    size_t before = io.out.size();
    p25TX.process();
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
