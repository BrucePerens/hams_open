#!/bin/sh
# Build the vendored ITURHFProp (ITU-R P.533 / P.372, C) out of tree and install it with its data.
# Usage: build_iturhfprop.sh [PREFIX]   (default /opt/hams/iturhfprop; needs gcc and make)
# Result: PREFIX/bin/ITURHFProp, PREFIX/lib/libp533.so, libp372.so, PREFIX/share/iturhfprop/data.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${1:-/opt/hams/iturhfprop}"
command -v gcc >/dev/null || { echo "build_iturhfprop.sh: gcc is not installed" >&2; exit 2; }
BUILD="$(mktemp -d "${TMPDIR:-/tmp}/iturhfprop-build.XXXXXX")"
trap 'rm -rf "$BUILD"' EXIT
cp -r "$HERE/iturhfprop/." "$BUILD/"
cd "$BUILD/Linux"
nice -n 15 make all prefix="$PREFIX" >"$BUILD/make.log" 2>&1 || { tail -30 "$BUILD/make.log" >&2; exit 1; }
make install prefix="$PREFIX" >"$BUILD/install.log" 2>&1 || { tail -30 "$BUILD/install.log" >&2; exit 1; }
echo "ITURHFProp installed in $PREFIX (set LD_LIBRARY_PATH=$PREFIX/lib)"
