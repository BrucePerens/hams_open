#!/bin/bash
# Build jt4_vectors from the official WSJT-X source (test oracle only, never shipped): reads message lines on stdin and prints
# "sent message|type|206 tones" using WSJT-X's own gen4.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11. Needs gfortran and gcc.
set -euo pipefail
W=$(cd "$1" && pwd)/lib
mkdir -p "$2"; OUT=$(cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/obj4"; cd "$OUT/obj4"
gcc -O1 -w -c "$W/igray.c" -o igray.o
printf 'void wsjt_tsan_acquire_first_call(void){}\nvoid wsjt_tsan_release_first_call(void){}\n' > tsan_first_call.c
gcc -O1 -w -c tsan_first_call.c
F="gfortran -O1 -w -fno-second-underscore -ffree-line-length-none -fallow-argument-mismatch -fno-range-check -I."
$F -c "$W/packjt.f90" "$W/jt4.f90" "$W/first_call_tsan.f90" "$W/fmtmsg.f90" "$W/chkmsg.f90" "$W/grid2deg.f90" "$W/deg2grid.f90" "$W/entail.f90" \
  "$W/encode232.f90" "$W/interleave4.f90" "$W/encode4.f90" "$W/getmet4.f90" "$W/gen4.f90"
$F -o "$OUT/jt4_vectors" "$HERE/jt4_vectors.f90" ./*.o
echo "built $OUT/jt4_vectors"
