#!/bin/bash
# Build WSJT-X's own FST4/FST4W message, code word and tone generator (fst4_vectors) and its simulator (fst4sim), for use ONLY
# as a test oracle (tests/integration/fst4_*.rs). Nothing here is linked into or shipped with product code.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11. Needs gfortran and gcc.
# Needs cmake and ninja too, and libfftw3-dev, for the decoder.
# Output: <out-dir>/fst4_vectors (stdin "0|K1ABC W9XYZ EN34"), <out-dir>/fst4sim (WSJT-X's own simulator, wav files in the cwd) and
# <out-dir>/dec/fst4_decode_pcm (WSJT-X's own FST4/FST4W decoder on a raw 16-bit file, our small driver around its decode_pcm).
set -euo pipefail
W=$(cd "$1/lib" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/obj"; cd "$OUT/obj"
F="-O1 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -fmax-array-constructor=100000 -w -I$W -I$W/fst4"
for f in hashing crc first_call_tsan chkcall fmtmsg 77bit/packjt77_schema 77bit/packjt77_grammar 77bit/packjt77 \
         77bit/decoder_codec_context hash wavhdr waveform_kernels fst4/get_crc24 fst4/encode240_101 fst4/encode240_74 \
         fst4/genfst4 fst4/gen_fst4wave fst4/lorentzian_fading; do
  gfortran $F -c "$W/$f.f90"
done
gcc -O1 -w -I"$W" -c "$W/wsprd/nhash.c" "$W/gran.c" "$W/lookup3.c" "$W/igray.c" "$HERE/tsan_stub.c"
gfortran $F -c "$W/gfsk_pulse.f90" "$W/ft8/watterson.f90"
gfortran $F -c "$HERE/four2a_stub.f90"
gfortran $F "$HERE/fst4_vectors.f90" ./*.o -o "$OUT/fst4_vectors"
gfortran $F "$W/fst4/fst4sim.f90" ./*.o -o "$OUT/fst4sim"

# WSJT-X's decoder: the sources its fst4_decode module needs (found by following module uses and calls), built with our driver.
mkdir -p "$OUT/dec"; cd "$OUT/dec"
SRC="decoder_engine_types fst4_decode fst4/fst4_osd_workspace fst4/decode240_74 fst4/decode240_101 fst4/gen_fst4wave fst4/fst4_baseline
 fst4/get_fst4_bitmetrics fst4/fastosd240_74 fst4/get_crc24 fst4/osd240_101 fst4/encode240_74 fst4/encode240_101 fst4/genfst4
 77bit/packjt77 77bit/packjt77_schema 77bit/packjt77_grammar 77bit/decoder_codec_context fftw3mod fftw_tsan timer_module blanker
 decoded_message bpdecode144 waveform_kernels pctile polyfit ft8/ft8b ft8/genft8 ft8/ft8_downsample ft8/sync8d ft8/twkfreq1
 ft8/decode174_91 ft8/subtractft8 ft8/encode174_91 ft8/get_crc14 ft8/osd174_91 ft8/encode174_91_nocrc ft8/gen_ft8wave chkcall
 indexx shell crc first_call_tsan peakup gfsk_pulse determ four2a"
{
  echo "cmake_minimum_required(VERSION 3.20)"
  echo "project(fst4_decoder_oracle Fortran C)"
  echo "set(CMAKE_Fortran_FLAGS \"-I$W -I$W/fst4 -I$W/ft8 -I$W/77bit -O2 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -w -fmax-array-constructor=1000000\")"
  echo "set(CMAKE_C_FLAGS \"-O2 -w\")"
  echo "add_library(wf STATIC"
  for f in $SRC; do echo "  $W/$f.f90"; done
  for c in fftw_plan_inplace.c lookup3.c wsprd/nhash.c gran.c; do echo "  $W/$c"; done
  echo "  $HERE/tsan_stub.c)"
  echo "add_executable(fst4_decode_pcm $HERE/fst4_decode_pcm.f90)"
  echo "target_link_libraries(fst4_decode_pcm wf fftw3f fftw3 m)"
} > CMakeLists.txt
cmake -G Ninja . > /dev/null && ninja > /dev/null
echo "oracle harness: $OUT/fst4_vectors, $OUT/fst4sim, $OUT/dec/fst4_decode_pcm"
