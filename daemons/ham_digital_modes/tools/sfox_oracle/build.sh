#!/bin/bash
# Build WSJT-X's own SuperFox message packer (sfox_pack_for_state) behind a small driver of ours (sfox_pack.f90),
# for use ONLY as a test oracle (tests/integration/sfox_oracle.rs). Nothing here is linked into or shipped with product code.
#   build.sh <wsjtx-source-dir> <out-dir>      (source: git clone https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11)
# Needs gfortran, gcc, cmake, ninja, libfftw3-dev. Output: <out-dir>/sfox_pack
set -euo pipefail
W=$(cd "$1/lib" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/b"; cd "$OUT/b"
SRC="packjt superfox/qpc/qpc_mod superfox/sfox_pack decoder_engine_types ft8/foxgen ft8/foxfilt ft8/encode174_91 fst4/get_crc24 77bit/packjt77 77bit/packjt77_schema 77bit/packjt77_grammar 77bit/decoder_codec_context
 fftw3mod fftw_tsan timer_module decoded_message waveform_kernels ft8/genft8 ft8/encode174_91_nocrc ft8/get_crc14 ft8/gen_ft8wave
 grid2deg deg2grid fmtmsg chkcall indexx shell crc first_call_tsan gfsk_pulse determ four2a hashing hash"
{
  echo "cmake_minimum_required(VERSION 3.20)"
  echo "project(sfox_oracle Fortran C)"
  echo "set(CMAKE_Fortran_FLAGS \"-I$W -I$W/ft8 -I$W/77bit -O2 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -w -fmax-array-constructor=1000000\")"
  echo "set(CMAKE_C_FLAGS \"-O2 -w\")"
  echo "add_library(wf STATIC"
  for f in $SRC; do echo "  $W/$f.f90"; done
  for c in superfox/qpc/nhash2.c fftw_plan_inplace.c lookup3.c wsprd/nhash.c gran.c; do echo "  $W/$c"; done
  echo "  $HERE/../fox_oracle/tsan_stub.c)"
  echo "add_executable(sfox_pack $HERE/sfox_pack.f90)"
  echo "target_link_libraries(sfox_pack wf fftw3f fftw3 m)"
} > CMakeLists.txt
cmake -G Ninja . > /dev/null && ninja > /dev/null
cp sfox_pack "$OUT/sfox_pack"
echo "oracle harness: $OUT/sfox_pack"
