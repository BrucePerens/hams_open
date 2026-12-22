#!/bin/sh
# Builds the Q65 codeword oracle (test only) from WSJT-X's own C sources. Usage: build.sh <wsjtx-source> <out-binary>
# WSJT-X is GPL-3.0: it is read, built and run here and never copied, linked into product code, packaged or installed.
set -eu
src="$1/lib/qra/q65"
here="$(cd "$(dirname "$0")" && pwd)"
gcc -O1 -I"$src" -o "$2" "$here/q65_vectors.c" "$src/q65.c" "$src/qracodes.c" "$src/qra15_65_64_irr_e23.c" \
    "$src/npfwht.c" "$src/pdmath.c" "$src/normrnd.c" -lm
