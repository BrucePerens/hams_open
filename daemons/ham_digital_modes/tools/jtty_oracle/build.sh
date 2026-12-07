#!/bin/bash
# Build the WSJT-X JTTY command-line tools (sjtty, rjtty) plus our jtty_frames harness from the
# official WSJT-X source, for use ONLY as a test oracle (tests/integration/jtty_oracle.rs). Nothing here is
# linked into or shipped with product code.
#
#   build.sh <wsjtx-source-dir> <out-dir>
#
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11 (or v3.2.0-rc1).
# Needs gfortran, cmake, ninja, libfftw3-dev.
set -euo pipefail
W=$(cd "$1" && pwd)
OUT=$2
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
cd "$W/lib"
files=""
for f in jtty/*.f90 waveform_kernels.f90 fftw_tsan.f90 fftw3mod.f90 chkcall.f90 ft8/watterson.f90 \
         gfsk_pulse.f90 twkfreq.f90 db.f90 four2a.f90 gran.c fftw_plan_inplace.c \
         77bit/packjt77_schema.f90 ft8/gen_ft8wave.f90 wavhdr.f90 77bit/packjt77_grammar.f90 77bit/packjt77.f90; do
  case $f in
    jtty/sjtty.f90|jtty/rjtty.f90|jtty/jtty.f90|jtty/sjtty_qrm.f90|jtty/jtty_spec.f90|jtty/jtty_codewords.f90|jtty/c_funcs.f90) continue;;
    *.c) ;;
    *) grep -q -i -E "^\s*program " "$f" && continue;;
  esac
  files="$files $W/lib/$f"
done
cat > "$OUT/CMakeLists.txt" <<EOT
cmake_minimum_required(VERSION 3.20)
project(jtty_oracle Fortran C)
set(CMAKE_Fortran_FLAGS "-O2 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -w -fmax-array-constructor=1000000")
set(CMAKE_C_FLAGS "-O2 -w")
include_directories(/usr/include)
add_library(wf STATIC $files $HERE/tsan_stub.c)
foreach(p sjtty rjtty)
  add_executable(\${p} $W/lib/jtty/\${p}.f90)
  target_link_libraries(\${p} wf fftw3f fftw3 m)
endforeach()
add_executable(jtty_frames $HERE/jtty_frames.f90)
target_link_libraries(jtty_frames wf fftw3f fftw3 m)
EOT
mkdir -p "$OUT/build"
cd "$OUT/build"
cmake -G Ninja "$OUT" > /dev/null
nice -n 15 ninja -j "${JOBS:-4}"
echo "oracle tools in $OUT/build: sjtty rjtty jtty_frames"
