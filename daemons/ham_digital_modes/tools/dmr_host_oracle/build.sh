#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Build a host harness around MMDVMHost's DMR data coding, for use ONLY as a test oracle
# (tests/integration/dmr_host_oracle.rs). Nothing here is linked into or shipped with product code.
#   build.sh <mmdvmhost-source-dir> <out-dir>
# A missing source dir is cloned at the pinned commit. Needs git and g++. Output: <out-dir>/mmdvmhost_dmr.
set -euo pipefail
PIN=c0fde1d4252dfd75b849b92e86dd7d6a7e265b13
HERE=$(cd "$(dirname "$0")" && pwd)
[ -d "$1" ] || git clone -q https://github.com/g4klx/MMDVMHost "$1"
SRC=$(cd "$1" && pwd)
[ "$(git -C "$SRC" rev-parse HEAD)" = "$PIN" ] || git -C "$SRC" checkout -q "$PIN"
mkdir -p "$2"; OUT=$(cd "$2" && pwd); B="$OUT/build"
mkdir -p "$B"
for f in Defines.h DMRDefines.h DMRTrellis DMRShortLC BPTC19696 Hamming Utils; do
  case $f in *.h) cp "$SRC/$f" "$B/" ;; *) cp "$SRC/$f.h" "$SRC/$f.cpp" "$B/" ;; esac
done
cp "$HERE/Log.h" "$HERE/main.cpp" "$B/"
g++ -O1 -w -std=c++17 -include ctime -include sys/time.h -I"$B" "$B"/*.cpp -o "$OUT/mmdvmhost_dmr"
echo "oracle harness: $OUT/mmdvmhost_dmr"
