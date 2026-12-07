#!/bin/sh
# Build the vendored voacapl (NTIA/ITS VOACAP, Fortran) with gfortran, out of tree, and install it.
# Usage: build_voacapl.sh [PREFIX]   (default /opt/hams/voacapl; needs gfortran and make)
# Serial make on purpose: upstream Fortran module dependencies race under make -j.
# Result: PREFIX/bin/voacapl and PREFIX/share/voacapl/itshfbc (the coefficient files; the daemon runs
# voacapl with this directory as its itshfbc root). Nothing is downloaded.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${1:-/opt/hams/voacapl}"
command -v gfortran >/dev/null || { echo "build_voacapl.sh: gfortran is not installed (apt install gfortran)" >&2; exit 2; }
BUILD="$(mktemp -d "${TMPDIR:-/tmp}/voacapl-build.XXXXXX")"
trap 'rm -rf "$BUILD"' EXIT
cd "$BUILD"
"$HERE/voacapl/configure" --prefix="$PREFIX" >configure.log 2>&1 || { tail -20 configure.log >&2; exit 1; }
nice -n 15 make >make.log 2>&1 || { tail -30 make.log >&2; exit 1; }
make install >install.log 2>&1 || { tail -30 install.log >&2; exit 1; }
echo "voacapl installed in $PREFIX"
