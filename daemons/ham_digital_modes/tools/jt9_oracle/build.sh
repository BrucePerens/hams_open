#!/bin/bash
# Build jt9_vectors from the official WSJT-X source (test oracle only, never shipped): reads message lines on stdin and prints
# "sent message|type|85 tones" using WSJT-X's own gen9.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11. Needs gfortran and gcc. Also builds jt9sim.
set -euo pipefail
W=$(cd "$1" && pwd)/lib
mkdir -p "$2"; OUT=$(cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/obj"; cd "$OUT/obj"
gcc -O1 -w -c "$W/igray.c" -o igray.o
F="gfortran -O1 -w -fno-second-underscore -ffree-line-length-none -fallow-argument-mismatch -fno-range-check -I."
$F -c "$W/packjt.f90" "$W/fmtmsg.f90" "$W/chkmsg.f90" "$W/grid2deg.f90" "$W/deg2grid.f90" "$W/entail.f90" "$W/encode232.f90" \
  "$W/interleave9.f90" "$W/graycode.f90" "$W/gen9.f90"
$F -o "$OUT/jt9_vectors" "$HERE/jt9_vectors.f90" ./*.o
# jt9sim: WSJT-X's own JT9 signal simulator, for tests/integration/jt9_oracle.rs
gcc -O1 -w -c "$W/gran.c" -o gran.o
gcc -O1 -w -c "$W/sgran.c" -o sgran.o
gcc -O1 -w -c "$W/init_random_seed.c" -o irs_c.o
$F -c "$W/wavhdr.f90" "$W/init_random_seed.f90" "$W/jt9fano.f90" "$W/fano232.f90"
$F -o "$OUT/jt9sim" "$W/jt9sim.f90" ./*.o -lm
echo "built $OUT/jt9_vectors and $OUT/jt9sim"
