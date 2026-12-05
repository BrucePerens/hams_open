#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Builds the hams.com "none" Dropbear (authenticated, integrity-protected, unencrypted ssh; docs/design/hams-ssh-unencrypted.md) for the host:
# the pinned upstream release plus patches/001-none-cipher.patch and localoptions.h. The only cipher it offers is "none", the only MAC
# hmac-sha2-256, so it is a separate binary set (hams-dropbear, hams-dbclient, hams-dropbearkey, hams-dropbearconvert) that is installed beside the
# stock Dropbear and never replaces it: a stock server cannot restrict which cipher a client picks.
# Usage: build_hams_dropbear.sh -o OUT_DIR [-c CACHE_DIR]     (CACHE_DIR keeps the downloaded tarball, default ~/.cache/hams/hams-ssh)
set -eu
VERSION=2025.89
SHA256=0d1f7ca711cfc336dc8a85e672cab9cfd8223a02fe2da0a4a7aeb58c9e113634
URL=https://matt.ucc.asn.au/dropbear/releases/dropbear-$VERSION.tar.bz2
here=$(cd "$(dirname "$0")" && pwd)
out= cache=${HOME:-/tmp}/.cache/hams/hams-ssh
while getopts o:c: opt; do
	case $opt in
	o) out=$OPTARG ;;
	c) cache=$OPTARG ;;
	*) exit 2 ;;
	esac
done
[ -n "$out" ] || { echo "usage: $0 -o OUT_DIR [-c CACHE_DIR]" >&2; exit 2; }
mkdir -p "$out" "$cache"
out=$(cd "$out" && pwd)
tarball=$cache/dropbear-$VERSION.tar.bz2
[ -f "$tarball" ] || { curl -fsSL -o "$tarball.part" "$URL" && mv "$tarball.part" "$tarball"; }
echo "$SHA256  $tarball" | sha256sum -c - >/dev/null || { echo "build_hams_dropbear: $tarball does not match the pinned checksum" >&2; exit 1; }
work=$(mktemp -d "${TMPDIR:-/tmp}/hams-dropbear.XXXXXX")
trap 'rm -rf "$work"' EXIT
tar -xjf "$tarball" -C "$work"
cd "$work/dropbear-$VERSION"
for p in "$here"/patches/*.patch; do patch -p1 -s < "$p"; done
cp "$here/localoptions.h" .
./configure --enable-bundled-libtom --disable-zlib --disable-pam --disable-lastlog --disable-utmp --disable-utmpx --disable-wtmp --disable-wtmpx >/dev/null
make -j"$(nproc)" PROGRAMS="dropbear dbclient dropbearkey dropbearconvert" >/dev/null
for p in dropbear dbclient dropbearkey dropbearconvert; do install -m 755 "$p" "$out/hams-$p"; done
ls "$out"
