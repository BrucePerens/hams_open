// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only harness around MMDVMHost's Project 25 coding. One request per line on stdin, one unit in hex on stdout.
//   H <nac> <mi 18 hex> <mfid> <alg> <kid> <talkgroup>    header data unit
//   1 <nac> <emergency> <talkgroup> <source>              link data unit 1, group call (voice and low speed data zero)
//   2 <nac> <mi 18 hex> <alg> <kid>                       link data unit 2
//   T <nac>                                               terminator
//   B <nac> <block 10 hex>                                trunking unit of one block (CRC and trellis added)
//   S <216 byte unit hex>                                 low speed data corrected in place
#include "P25Data.h"
#include "P25Trellis.h"
#include "P25Utils.h"
#include "CRC.h"
#include "P25NID.h"
#include "P25LowSpeedData.h"
#include "P25Defines.h"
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
    unsigned char frame[216] = {0};
    unsigned length = P25_LDU_FRAME_LENGTH_BYTES;
    CP25Data data;
    data.reset();
    if (kind == "S") {
      unhex(word(in), frame);
      CP25LowSpeedData lsd;
      lsd.process(frame);
    } else if (kind == "B") {
      CP25NID nid(num(in));
      std::memcpy(frame, P25_SYNC_BYTES, P25_SYNC_LENGTH_BYTES);
      unsigned char block[12] = {0}, raw[25] = {0};
      unhex(word(in), block);
      CCRC::addCCITT162(block, 12U);
      CP25Trellis().encode12(block, raw);
      nid.encode(frame, P25_DUID_TSDU);
      CP25Utils::encode(raw, frame, 114U, 318U);
      length = P25_TSDU_FRAME_LENGTH_BYTES;
    } else {
      CP25NID nid(num(in));
      std::memcpy(frame, P25_SYNC_BYTES, P25_SYNC_LENGTH_BYTES);
      if (kind == "H") {
        unsigned char mi[9];
        unhex(word(in), mi);
        data.setMI(mi);
        data.setMFId(num(in));
        data.setAlgId(num(in));
        data.setKId(num(in));
        data.setDstId(num(in));
        nid.encode(frame, P25_DUID_HEADER);
        data.encodeHeader(frame);
        length = P25_HDR_FRAME_LENGTH_BYTES;
      } else if (kind == "1") {
        data.setLCF(P25_LCF_GROUP);
        data.setMFId(0);
        data.setEmergency(num(in) != 0);
        data.setDstId(num(in));
        data.setSrcId(num(in));
        nid.encode(frame, P25_DUID_LDU1);
        data.encodeLDU1(frame);
      } else if (kind == "2") {
        unsigned char mi[9];
        unhex(word(in), mi);
        data.setMI(mi);
        data.setAlgId(num(in));
        data.setKId(num(in));
        nid.encode(frame, P25_DUID_LDU2);
        data.encodeLDU2(frame);
      } else {
        nid.encode(frame, P25_DUID_TERM);
        length = P25_TERM_FRAME_LENGTH_BYTES;
      }
    }
    for (unsigned i = 0; i < length; i++)
      printf("%02x", frame[i]);
    printf("\n");
  }
  return 0;
}
