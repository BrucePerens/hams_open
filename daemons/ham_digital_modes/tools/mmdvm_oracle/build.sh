#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Build host harnesses around MMDVM's own modem classes, for use ONLY as a test oracle
# (tests/integration/mmdvm_oracle_*.rs). Nothing here is linked into or shipped with product code.
#   build.sh <mmdvm-source-dir> <out-dir> [mmdvmhost-source-dir]
# A missing source dir is cloned at the pinned commit. Needs git and g++. Output: <out-dir>/mmdvm_dstar,
# mmdvm_ysf, mmdvm_dmr, mmdvm_p25, mmdvm_nxdn, mmdvmhost_p25 and mmdvmhost_nxdn (the host program's coding; source defaults to <mmdvm-source-dir>-host).
set -euo pipefail
PIN=44c3324e8ba6eee4d27b337d5c78e895a5e7efa4
HOST_PIN=c0fde1d4252dfd75b849b92e86dd7d6a7e265b13
HERE=$(cd "$(dirname "$0")" && pwd)
[ -d "$1" ] || git clone -q https://github.com/g4klx/MMDVM "$1"
SRC=$(cd "$1" && pwd)
[ "$(git -C "$SRC" rev-parse HEAD)" = "$PIN" ] || git -C "$SRC" checkout -q "$PIN"
mkdir -p "$2"; OUT=$(cd "$2" && pwd); B="$OUT/build"
mkdir -p "$B"
for f in Config.h RingBuffer.h RingBuffer.impl.h Utils.h Utils.cpp DStarDefines.h DStarRX.h DStarRX.cpp DStarTX.h DStarTX.cpp \
         YSFDefines.h YSFRX.h YSFRX.cpp YSFTX.h YSFTX.cpp \
         DMRDefines.h DMRSlotType.h DMRSlotType.cpp DMRDMOTX.h DMRDMOTX.cpp DMRDMORX.h DMRDMORX.cpp \
         P25Defines.h P25RX.h P25RX.cpp P25TX.h P25TX.cpp \
         NXDNDefines.h NXDNRX.h NXDNRX.cpp NXDNTX.h NXDNTX.cpp; do
  cp "$SRC/$f" "$B/"
done
# The stubs replace the firmware's headers of the same name, so they go in last.
cp "$HERE"/stubs/* "$B/"
# The receive filters' coefficient tables, as IO.cpp has them.
awk '/^static q15_t +(GAUSSIAN_0_5|RRC_0_2|BOXCAR5|NXDN_0_2|NXDN_ISINC)_FILTER\[\]/ { t = 1 } t { print } t && /};/ { t = 0 }
     /^const uint16_t (GAUSSIAN_0_5|RRC_0_2|BOXCAR5|NXDN_0_2|NXDN_ISINC)_FILTER_LEN/ { print }' "$SRC/IO.cpp" > "$B/rx_filters.h"
# Zero-initialised locals: the firmware's header transmit reads one byte past its 41 byte header.
CXX=(g++ -O1 -w -std=c++17 -ftrivial-auto-var-init=zero -DSTM32F4XX -I"$B")
"${CXX[@]}" "$B/dstar_main.cpp" "$B/DStarRX.cpp" "$B/DStarTX.cpp" "$B/Utils.cpp" -o "$OUT/mmdvm_dstar"
"${CXX[@]}" "$B/ysf_main.cpp" "$B/YSFRX.cpp" "$B/YSFTX.cpp" "$B/Utils.cpp" -o "$OUT/mmdvm_ysf"
"${CXX[@]}" "$B/dmr_main.cpp" "$B/DMRDMOTX.cpp" "$B/DMRDMORX.cpp" "$B/DMRSlotType.cpp" "$B/Utils.cpp" -o "$OUT/mmdvm_dmr"
"${CXX[@]}" "$B/p25_main.cpp" "$B/P25RX.cpp" "$B/P25TX.cpp" "$B/Utils.cpp" -o "$OUT/mmdvm_p25"
"${CXX[@]}" "$B/nxdn_main.cpp" "$B/NXDNRX.cpp" "$B/NXDNTX.cpp" "$B/Utils.cpp" -o "$OUT/mmdvm_nxdn"
HOST=${3:-$SRC-host}
[ -d "$HOST" ] || git clone -q https://github.com/g4klx/MMDVMHost "$HOST"
[ "$(git -C "$HOST" rev-parse HEAD)" = "$HOST_PIN" ] || git -C "$HOST" checkout -q "$HOST_PIN"
H="$OUT/build-host"; mkdir -p "$H"
for f in Defines.h Utils BCH Golay24128 Hamming RS634717 RS.h CRC P25Defines.h P25Data P25NID P25Utils P25Trellis P25LowSpeedData \
         NXDNDefines.h NXDNConvolution NXDNCRC NXDNLICH NXDNSACCH NXDNFACCH1 NXDNUDCH; do
  case $f in *.h) cp "$HOST/$f" "$H/" ;; *) cp "$HOST/$f.h" "$HOST/$f.cpp" "$H/" ;; esac
done
cp "$HERE/host/Log.h" "$H/"
# The host program's scrambler table, which its control code keeps to itself.
awk '/^const unsigned char SCRAMBLER\[\]/ { t = 1 } t { print } t && /};/ { t = 0 }' "$HOST/NXDNControl.cpp" > "$H/nxdn_scrambler.h"
HOSTCXX=(g++ -O1 -w -std=c++17 -ftrivial-auto-var-init=zero -include ctime -include sys/time.h -I"$H")
"${HOSTCXX[@]}" "$H"/{P25,BCH,Golay,Hamming,RS,CRC,Utils}*.cpp "$HERE/host/p25_host_main.cpp" -o "$OUT/mmdvmhost_p25"
"${HOSTCXX[@]}" "$H"/{NXDN,Utils}*.cpp "$HERE/host/nxdn_host_main.cpp" -o "$OUT/mmdvmhost_nxdn"
echo "oracle harnesses: $OUT/mmdvm_dstar rx|tx, $OUT/mmdvm_ysf rx|tx, $OUT/mmdvm_dmr rx|tx, $OUT/mmdvm_p25 rx|tx, $OUT/mmdvm_nxdn rx|tx, $OUT/mmdvmhost_p25, $OUT/mmdvmhost_nxdn"
