// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVMHost's DMR data coding. One request per line on stdin: "1 <12 bytes hex>" (rate 1/2,
// BPTC) or "3 <18 bytes hex>" (rate 3/4, trellis). One 33 byte burst in hex on stdout, its centre bits zero.
#include "BPTC19696.h"
#include "DMRTrellis.h"
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <string>

int main() {
  std::string line;
  while (std::getline(std::cin, line)) {
    unsigned char data[18] = {0}, burst[33] = {0};
    for (size_t i = 2; i + 1 < line.size() && (i - 2) / 2 < sizeof(data); i += 2)
      data[(i - 2) / 2] = std::strtoul(line.substr(i, 2).c_str(), 0, 16);
    if (line[0] == '3') {
      CDMRTrellis trellis;
      trellis.encode(data, burst);
    } else {
      CBPTC19696 bptc;
      bptc.encode(data, burst);
    }
    for (unsigned char b : burst)
      printf("%02x", b);
    printf("\n");
  }
  return 0;
}
