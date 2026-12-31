#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds WSJT-X's own SuperFox programs (sftx, sfoxsim, sfrx) and our driver sfqpc_enc from an official source checkout,
# to be run as black boxes (test oracle and benchmark opponent). Nothing built here goes into the CC0 crate.
#   build_wsjtx_oracle.sh <wsjtx-source-dir> <out-dir>     (git clone --branch v3.3.0-beta11 https://github.com/WSJTX/wsjtx)
# CLEAN ROOM: the files under lib/superfox/qpc/ are compiled WITHOUT being displayed. All compiler output goes to
# /dev/null because gcc and gfortran quote source lines in diagnostics. Only file NAMES of failures are printed.
# Do not "debug" a failure by removing that redirection.
set -uo pipefail
W=$(cd "$1" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/obj" "$OUT/gen"; cd "$OUT/obj" || exit 1
# the two generated headers sfrx's sources include
printf "      ntag=0\n" > "$OUT/gen/gtag.f90"
# file names only, from the lists in CMake/Sources.cmake
list() { sed -n "/^set *($1\$/,/^ *)/p" "$W/CMake/Sources.cmake" | grep -oE '(lib|models|widgets|Modulator)[A-Za-z0-9_./-]*\.(f90|f|c)' ; }
FFLAGS="-O2 -w -fopenmp -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -fmax-array-constructor=1000000 -I$W/lib -I$W/lib/ft8 -I$W/lib/77bit -I$W/lib/superfox -I$OUT/gen -I."
CFLAGS="-O2 -w -fopenmp -I$W/lib -I$W/lib/superfox -I$W"
pending="$(list wsjt_FSRCS) $(list wsjt_CSRCS)"
while :; do
  next=""; progress=0
  for f in $pending; do
    o=$(echo "$f" | tr / _); o="${o%.*}.o"
    case $f in
      *.c) gcc $CFLAGS -c "$W/$f" -o "$o" >/dev/null 2>&1 ;;
      *)   gfortran $FFLAGS -c "$W/$f" -o "$o" >/dev/null 2>&1 ;;
    esac && progress=1 || next="$next $f"
  done
  pending=$next
  [ $progress = 1 ] && [ -n "$pending" ] || break
done
echo "not compiled (not needed unless a link below fails):$pending"
rm -f libwf.a; ar rcs libwf.a ./*.o
link() { gfortran $FFLAGS "$1" -o "$OUT/$2" libwf.a $(cat "$OUT/extra" 2>/dev/null) -lfftw3f -lfftw3f_threads -lfftw3 -lstdc++ -lm 2>"$OUT/$2.link" ; }
for p in sfrx sftx sfoxsim; do link "$W/lib/superfox/$p.f90" $p && echo "built $p" || { echo "LINK FAILED $p"; grep -oE "undefined reference to .*" "$OUT/$p.link" | sort -u | head; }; done
link "$HERE/sfqpc_enc.f90" sfqpc_enc && echo "built sfqpc_enc" || grep -oE "undefined reference to .*" "$OUT/sfqpc_enc.link" | sort -u | head
