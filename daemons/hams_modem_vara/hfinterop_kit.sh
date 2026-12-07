#!/bin/bash
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# Make our modem testable with hfinterop (https://github.com/sstjohn/hfinterop, AGPL-3.0), the offline PCM
# interoperability bench for VARA implementations.  No radio, sound card or transmitter is involved.
#
# Our vendor/xara crates were imported from xara-streisand 0.2.0 (commit b0b8a65, MIT; see PROVENANCE.md), which is
# the commit hfinterop's xara-streisand kit pins.  That kit compiles upstream's station glue (crates/xara, not
# imported here) against the four library crates.  This script builds a git mirror of upstream b0b8a65 with our four
# crates and vectors laid over it, so the unchanged kit builds and runs our modem code:
#
#   hfinterop_kit.sh UPSTREAM_CHECKOUT MIRROR_DIR
#   hfinterop --kit xara-streisand setup --xara-url MIRROR_DIR --xara-ref <printed commit>
#   hfinterop pair --a xara-streisand --b opennms --keep-going --out RUN_DIR
#
# This setup replaces the active stock xara-streisand build (HFMODEM_INTEROP_CACHE moves every kit's cache, so it cannot
# keep the two apart); run `hfinterop --kit xara-streisand setup` to go back to stock.
set -euo pipefail

if [ $# -ne 2 ]; then
    echo "usage: $0 UPSTREAM_XARA_STREISAND_CHECKOUT MIRROR_DIR" >&2
    exit 2
fi
upstream=$1
mirror=$2
base=b0b8a65e8528226b647735f3b453c16ce17c2c17
here=$(cd "$(dirname "$0")" && pwd)
vendor=$here/vendor/xara

if [ -e "$mirror" ]; then
    echo "$mirror exists; give a new directory" >&2
    exit 2
fi
mkdir -p "$mirror"
git -C "$upstream" archive "$base" | tar -x -C "$mirror"
for part in crates/xara-phy crates/xara-arq crates/xara-host crates/xara-testkit vectors; do
    rm -rf "${mirror:?}/$part"
    cp -a "$vendor/$part" "$mirror/$part"
done
ours=$(git -C "$here" rev-parse HEAD 2>/dev/null || echo unknown)
git -C "$mirror" init -q
git -C "$mirror" add -A
git -C "$mirror" -c user.name=hfinterop-kit -c user.email=hfinterop-kit@localhost \
    commit -q -m "xara-streisand $base with hams_modem_vara vendor crates from $ours"
git -C "$mirror" rev-parse HEAD
