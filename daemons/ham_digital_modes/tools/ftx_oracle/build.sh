#!/bin/bash
# Build WSJT-X's own FT8/FT4 message and tone generators into one tiny harness (ftx_frames), for
# use ONLY as a test oracle. Nothing here is linked into or shipped with product code.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11
# Needs gfortran, cmake, ninja, libfftw3-dev.
set -euo pipefail
W=$(cd "$1" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
cd "$W/lib"
files=""
for f in crc.f90 first_call_tsan.f90 chkcall.f90 fmtmsg.f90 77bit/packjt77_schema.f90 77bit/packjt77_grammar.f90 \
         77bit/packjt77.f90 77bit/decoder_codec_context.f90 ft8/genft8.f90 ft8/encode174_91.f90 ft8/watterson.f90 ft4/genft4.f90 ft4/gen_ft4wave.f90 waveform_kernels.f90 gfsk_pulse.f90 \
         wavhdr.f90 fftw_tsan.f90 fftw3mod.f90 four2a.f90 gran.c sgran.c init_random_seed.c fftw_plan_inplace.c; do
  files="$files $W/lib/$f"
done
cat > "$OUT/CMakeLists.txt" <<EOT
cmake_minimum_required(VERSION 3.20)
project(ftx_oracle Fortran C)
set(CMAKE_Fortran_FLAGS "-I$W/lib/ft4 -O2 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -w -fmax-array-constructor=1000000")
set(CMAKE_C_FLAGS "-O2 -w")
add_library(wf STATIC $files $HERE/tsan_stub.c)
add_executable(ft4_wave $HERE/ft4_wave.f90)
target_link_libraries(ft4_wave wf fftw3f fftw3 m)
add_executable(ft4sim $W/lib/ft4/ft4sim.f90)
target_link_libraries(ft4sim wf fftw3f fftw3 m)
add_executable(unpack_bits $HERE/unpack_bits.f90)
target_link_libraries(unpack_bits wf fftw3f fftw3 m)
add_executable(ftx_frames $HERE/ftx_frames.f90)
target_link_libraries(ftx_frames wf fftw3f fftw3 m)
EOT
mkdir -p "$OUT/build" && cd "$OUT/build" && cmake -G Ninja "$OUT" >/dev/null && nice -n 15 ninja -j "${JOBS:-4}"
echo "oracle harnesses: $OUT/build/ftx_frames \"MESSAGE\"   $OUT/build/ft4_wave \"MESSAGE\" F0"
