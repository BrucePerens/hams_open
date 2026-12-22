#!/bin/bash
# Build jt65_vectors from the official WSJT-X source (test oracle only, never shipped): reads message lines on stdin and prints
# "sent message|type|126 tones" using WSJT-X's own gen65.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11. Needs gfortran and gcc.
set -euo pipefail
W=$(cd "$1" && pwd)/lib
mkdir -p "$2"; OUT=$(cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/obj"
for f in init_rs encode_rs decode_rs; do gcc -O1 -w -DBIGSYM -c -I"$W/ftrsd" -I"$W" "$W/ftrsd/$f.c" -o "$OUT/obj/$f.o"; done
gcc -O1 -w -c -I"$W" "$W/wrapkarn.c" -o "$OUT/obj/wrapkarn.o"
gcc -O1 -w -c "$W/igray.c" -o "$OUT/obj/igray.o"
cd "$OUT"
gfortran -O1 -w -fno-second-underscore -ffree-line-length-none -fallow-argument-mismatch -fno-range-check -o jt65_vectors \
  "$HERE/jt65_vectors.f90" "$W/packjt.f90" "$W/gen65.f90" "$W/fmtmsg.f90" "$W/chkmsg.f90" "$W/grid2deg.f90" "$W/deg2grid.f90" \
  "$W/interleave63.f90" "$W/graycode65.f90" "$W/move.f90" obj/*.o
echo "built $OUT/jt65_vectors"
