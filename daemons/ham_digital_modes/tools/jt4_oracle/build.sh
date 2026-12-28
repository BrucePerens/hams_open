#!/bin/bash
# Build jt4_vectors from the official WSJT-X source (test oracle only, never shipped): reads message lines on stdin and prints
# "sent message|type|206 tones" using WSJT-X's own gen4.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11. Needs gfortran, gcc and libfftw3-dev. Also builds jt4sim.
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
# jt4sim: WSJT-X's own JT4 signal simulator, for tests/integration/jt4_oracle.rs
gcc -O1 -w -c "$W/gran.c"
$F -c "$W/wavhdr.f90" "$W/fftw3mod.f90" "$W/fftw_tsan.f90" "$W/four2a.f90"
printf 'void wsjt_tsan_acquire_fftw(void){}\nvoid wsjt_tsan_release_fftw(void){}\nvoid wsjt_tsan_acquire_four2a_setup(void){}\nvoid wsjt_tsan_release_four2a_setup(void){}\n' > tsan_fftw.c
gcc -O1 -w -c tsan_fftw.c
$F -o "$OUT/jt4sim" "$W/jt4sim.f90" ./*.o "$W/fftw_plan_inplace.c" -lfftw3f -lfftw3 -lm
echo "built $OUT/jt4_vectors and $OUT/jt4sim"
