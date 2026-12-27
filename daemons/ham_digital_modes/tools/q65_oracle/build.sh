#!/bin/bash
# Builds the Q65 test oracles from WSJT-X's own sources (never shipped, never linked into product code):
#   q65_vectors  codeword of 13 six-bit message symbols (stdin lines), from WSJT-X's own q65_encode
#   q65_ff_vectors  WSJT-X's fast-fading metric on made-up energies (q65_ff_vectors.c)
#   q65_ap_vectors  WSJT-X's a priori masks for AP types 1 to 6 (q65_ap_vectors.f90)
#   q65sim       WSJT-X's own Q65 signal simulator (wav files in the cwd)
#   q65_decode_pcm  WSJT-X's own Q65 decoder on a raw 16-bit file, behind our small driver (q65_decode_pcm.f90)
# Usage: build.sh <wsjtx-source> <out-dir>. Source: https://github.com/WSJTX/wsjtx at v3.3.0-beta11. Needs gcc, gfortran, cmake, ninja
# and libfftw3-dev. WSJT-X is GPL-3.0: it is read, built and run here and never copied, packaged or installed.
set -euo pipefail
W=$(cd "$1/lib" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
Q="$W/qra/q65"
gcc -O1 -I"$Q" -o "$OUT/q65_vectors" "$HERE/q65_vectors.c" "$Q/q65.c" "$Q/qracodes.c" "$Q/qra15_65_64_irr_e23.c" \
    "$Q/npfwht.c" "$Q/pdmath.c" "$Q/normrnd.c" -lm
gcc -O1 -I"$Q" -o "$OUT/q65_ff_vectors" "$HERE/q65_ff_vectors.c" "$Q/q65.c" "$Q/qracodes.c" "$Q/qra15_65_64_irr_e23.c" \
    "$Q/npfwht.c" "$Q/pdmath.c" "$Q/normrnd.c" -lm

# The sources q65sim needs (found by following module uses and calls), built with a four2a stand-in.
SRC="qra/q65/q65 qra/q65/q65_callers qra/q65/q65_workspace qra/q65/genq65 types prog_args 77bit/packjt77 77bit/packjt77_grammar
 77bit/packjt77_schema 77bit/decoder_codec_context fftw_tsan fftw3mod timer_module q65_codec packjt wavhdr hashing hash crc
 first_call_tsan chkcall fmtmsg deg2grid grid2deg db indexx pctile qra/q65/q65_ap smo121 shell
 q65_decode ft8_decode ft8/genft8 ft8/ft8_a7 decoder_engine_types decoded_message ft8/ft8apset qra/q65/q65_loops qra/q65/q65_set_list qra/q65/q65_set_list2 sec0 spec64 twkfreq"
mkdir -p "$OUT/sim"; cd "$OUT/sim"
{
  echo "cmake_minimum_required(VERSION 3.20)"
  echo "project(q65_oracle Fortran C)"
  echo "set(CMAKE_Fortran_FLAGS \"-I$W -I$Q -O1 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -w -fmax-array-constructor=1000000\")"
  echo "set(CMAKE_C_FLAGS \"-O1 -w -I$Q\")"
  echo "add_library(wf STATIC"
  for f in $SRC; do
    if [ -f "$W/$f.f90" ]; then echo "  $W/$f.f90"; else echo "  $W/$f.F90"; fi
  done
  for c in gran.c lookup3.c igray.c wsprd/nhash.c fftw_plan_inplace.c qra/q65/q65_subs.c qra/q65/q65.c qra/q65/qracodes.c \
           qra/q65/qra15_65_64_irr_e23.c qra/q65/npfwht.c qra/q65/pdmath.c qra/q65/normrnd.c; do echo "  $W/$c"; done
  echo "  $HERE/tsan_stub.c $HERE/four2a_stub.f90)"
  echo "add_executable(q65sim $Q/q65sim.f90)"
  echo "target_link_libraries(q65sim wf fftw3f fftw3 m)"
  echo "add_executable(q65_decode_pcm $HERE/q65_decode_pcm.f90)"
  echo "target_link_libraries(q65_decode_pcm wf fftw3f fftw3 m)"
  echo "add_executable(q65_ap_vectors $HERE/q65_ap_vectors.f90)"
  echo "target_link_libraries(q65_ap_vectors wf fftw3f fftw3 m)"
} > CMakeLists.txt
cmake -G Ninja . > /dev/null && ninja > /dev/null
cp q65sim q65_decode_pcm q65_ap_vectors "$OUT/"
echo "oracles: $OUT/q65_vectors, $OUT/q65sim, $OUT/q65_decode_pcm"
