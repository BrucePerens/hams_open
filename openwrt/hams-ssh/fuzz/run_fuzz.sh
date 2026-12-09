#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Builds the patched hams Dropbear source tree (same tarball and patches as build_hams_dropbear.sh), copies the in-band certificate code out of it and
# runs the libFuzzer harness (clang -fsanitize=fuzzer,address,undefined).
# Usage: fuzz/run_fuzz.sh [SECONDS] [WORK_DIR]     (default 60 s; WORK_DIR keeps corpus and crash files, default a new mktemp -d;
# SECONDS 0 only replays fuzz/regress/*, the inputs of past findings, and exits non-zero if one still fails)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
secs=${1:-60}
work=${2:-$(mktemp -d "${TMPDIR:-/tmp}/hams-fuzz.XXXXXX")}
mkdir -p "$work"
version=$(sed -n 's/^VERSION=//p' "$here/../build_hams_dropbear.sh")
sha=$(sed -n 's/^SHA256=//p' "$here/../build_hams_dropbear.sh")
cache=${HOME:-/tmp}/.cache/hams/hams-ssh
mkdir -p "$cache"
tarball=$cache/dropbear-$version.tar.bz2
[ -f "$tarball" ] || curl -fsSL --max-time 300 -o "$tarball" "https://matt.ucc.asn.au/dropbear/releases/dropbear-$version.tar.bz2"
echo "$sha  $tarball" | sha256sum -c - >/dev/null
rm -rf "$work/src"; mkdir -p "$work/src"
tar -xjf "$tarball" -C "$work/src"
cd "$work/src/dropbear-$version"
for p in "$here"/../patches/*.patch; do patch -p1 -s < "$p"; done
"$here/extract.sh" . "$work/extracted.inc"
clang -g -O1 -fsanitize=fuzzer,address,undefined -fno-sanitize-recover=undefined -I"$work" -I"$here" $(grep -q hams_peer_over "$work/extracted.inc" && echo -DHAMS_PEER_OVER) \
	-o "$work/fuzz_in_band_cert" "$here/fuzz_in_band_cert.c"
cd "$work"
if [ "$secs" = 0 ]; then exec ./fuzz_in_band_cert "$here"/regress/*; fi
mkdir -p corpus
./fuzz_in_band_cert -max_total_time="$secs" -max_len=20000 -timeout=20 -rss_limit_mb=1024 -jobs=4 -workers=4 corpus
