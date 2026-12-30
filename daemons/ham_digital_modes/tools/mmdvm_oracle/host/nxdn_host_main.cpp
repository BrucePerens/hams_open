// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVMHost's NXDN coding. One request per line on stdin, one scrambled 48 byte frame in
// hex on stdout.
//   T <rfct> <functional> <option> <outbound> <ran> <structure> <18 bits, 6 hex> <half> <half>
//       where a half is V<36 hex> (voice bits) or C<20 hex> (FACCH1 message)
//   U <rfct> <outbound> <ran> <structure> <44 hex>
#include "NXDNDefines.h"
#include "NXDNFACCH1.h"
#include "NXDNLICH.h"
#include "NXDNSACCH.h"
#include "NXDNUDCH.h"
#include "nxdn_scrambler.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <sstream>
#include <string>

static std::string word(std::istringstream& in) { std::string s; in >> s; return s; }
static unsigned num(std::istringstream& in) { return std::strtoul(word(in).c_str(), 0, 0); }
static void unhex(const std::string& s, unsigned char* out) {
  for (size_t i = 0; i + 1 < s.size(); i += 2)
    out[i / 2] = std::strtoul(s.substr(i, 2).c_str(), 0, 16);
}

int main() {
  std::string line;
  while (std::getline(std::cin, line)) {
    std::istringstream in(line);
    std::string kind = word(in);
    unsigned char frame[NXDN_FRAME_LENGTH_BYTES] = {0};
    std::memcpy(frame, NXDN_FSW_BYTES, 2);
    frame[2] = NXDN_FSW_BYTES[2];
    CNXDNLICH lich;
    lich.setRaw(0);
    lich.setRFCT(num(in));
    if (kind == "T") {
      lich.setFCT(num(in));
      unsigned option = num(in);
      lich.setOption(option);
      lich.setDirection(num(in));
      lich.encode(frame);
      CNXDNSACCH sacch;
      unsigned char raw[5] = {0};
      sacch.setRaw(raw);
      sacch.setRAN(num(in));
      sacch.setStructure(num(in));
      unsigned char bits[3];
      unhex(word(in), bits);
      sacch.setData(bits);
      sacch.encode(frame);
      for (unsigned h = 0; h < 2; h++) {
        std::string half = word(in);
        unsigned at = NXDN_FSW_LICH_SACCH_LENGTH_BITS + h * NXDN_FACCH1_LENGTH_BITS;
        if (half[0] == 'V') {
          unhex(half.substr(1), frame + at / 8);
        } else {
          unsigned char message[10];
          unhex(half.substr(1), message);
          CNXDNFACCH1 facch;
          unsigned char clear[12] = {0};
          facch.setRaw(clear);
          facch.setData(message);
          facch.encode(frame, at);
        }
      }
    } else {
      lich.setFCT(NXDN_LICH_USC_UDCH);
      lich.setDirection(num(in));
      lich.encode(frame);
      unsigned char raw[25] = {0};
      unsigned ran = num(in);
      raw[0] = (num(in) << 6) | ran;
      unhex(word(in), raw + 1);
      CNXDNUDCH udch;
      udch.setRaw(raw);
      udch.encode(frame);
    }
    for (unsigned i = 0; i < sizeof(SCRAMBLER); i++)
      frame[i] ^= SCRAMBLER[i];
    for (unsigned char b : frame)
      printf("%02x", b);
    printf("\n");
  }
  return 0;
}
