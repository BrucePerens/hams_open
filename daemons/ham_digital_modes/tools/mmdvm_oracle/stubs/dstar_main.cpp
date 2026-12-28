// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only stand-in for MMDVM's hardware layer. See ../README.md.
#pragma once
// mmdvm_dstar rx: 24 kHz s16le discriminator samples on stdin -> MMDVM's CDStarRX -> the host lines on stdout.
// mmdvm_dstar tx: "H <41 bytes hex>", "D <12 bytes hex>" and "E" lines on stdin -> CDStarTX -> samples on stdout.
#include "Globals.h"
#include "rx_filters.h"
#include <stdlib.h>
#include <string>
#include <iostream>

bool m_tx = false;
CSerialPort serial;
CIO io;
static CDStarRX dstarRX;
static CDStarTX dstarTX;

static void rx() {
  static q15_t state[GAUSSIAN_0_5_FILTER_LEN];
  arm_fir_instance_q15 filter = {GAUSSIAN_0_5_FILTER_LEN, state, GAUSSIAN_0_5_FILTER};
  q15_t in[2], out[2];
  uint16_t rssi[2] = {0, 0};
  while (fread(in, sizeof(q15_t), 2, stdin) == 2) {
    arm_fir_fast_q15(&filter, in, out, 2);
    dstarRX.samples(out, rssi, 2);
  }
}

// Runs the transmitter until it has nothing left to put out.
static void drain() {
  for (int idle = 0; idle < 3;) {
    size_t before = io.out.size();
    dstarTX.process();
    idle = io.out.size() == before ? idle + 1 : 0;
  }
}

static void tx() {
  std::string line;
  while (std::getline(std::cin, line)) {
    uint8_t data[64];
    uint16_t n = 0;
    for (size_t i = 2; i + 1 < line.size() && n < sizeof(data); i += 2)
      data[n++] = uint8_t(strtoul(line.substr(i, 2).c_str(), 0, 16));
    uint8_t err = line[0] == 'H' ? dstarTX.writeHeader(data, n)
                : line[0] == 'D' ? dstarTX.writeData(data, n)
                                 : dstarTX.writeEOT();
    if (err != 0)
      exit(1);
    drain();
  }
  fwrite(io.out.data(), sizeof(q15_t), io.out.size(), stdout);
}

int main(int argc, char** argv) {
  if (argc != 2)
    return 2;
  std::string(argv[1]) == "tx" ? tx() : rx();
  return 0;
}
