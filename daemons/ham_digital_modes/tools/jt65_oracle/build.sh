#!/bin/bash
# Build jt65_vectors from the official WSJT-X source (test oracle only, never shipped): reads message lines on stdin and prints
# "sent message|type|126 tones" using WSJT-X's own gen65.
#   build.sh <wsjtx-source-dir> <out-dir>
# Also builds jt65sim (needs libfftw3-dev).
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
# jt65sim: WSJT-X's own JT65 signal simulator, for tests/integration/jt65_oracle.rs
mkdir -p "$OUT/sim"
gcc -O1 -w -c "$W/gran.c" -o "$OUT/sim/gran.o"
gcc -O1 -w -c "$W/sgran.c" -o "$OUT/sim/sgran.o"
gcc -O1 -w -c "$W/init_random_seed.c" -o "$OUT/sim/init_random_seed_c.o"
gcc -O1 -w -c "$HERE/../jtty_oracle/tsan_stub.c" -o "$OUT/sim/tsan_stub.o"
(cd "$OUT/sim" && gfortran -O1 -w -fno-second-underscore -ffree-line-length-none -fallow-argument-mismatch -fno-range-check -I. -o "$OUT/jt65sim" \
  "$W/options.f90" "$W/wavhdr.f90" "$W/packjt.f90" "$W/fftw3mod.f90" "$W/fftw_tsan.f90" "$W/jt65sim.f90" "$W/four2a.f90" "$W/fmtmsg.f90" \
  "$W/chkmsg.f90" "$W/grid2deg.f90" "$W/deg2grid.f90" "$W/interleave63.f90" "$W/graycode65.f90" "$W/move.f90" "$W/init_random_seed.f90" \
  "$W/fftw_plan_inplace.c" gran.o sgran.o init_random_seed_c.o tsan_stub.o "$OUT"/obj/*.o -lfftw3f -lfftw3 -lm)
echo "built $OUT/jt65_vectors and $OUT/jt65sim"
