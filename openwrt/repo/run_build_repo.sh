#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Hourly job for the package-repository build host: update a private clone of hams_open main, run build_repo.py, and
# (only if HAMS_WRT_RSYNC is set) copy the finished directory to the web host. Settings come from
# ${HAMS_WRT_ENV:-$HOME/.config/hams-wrt-repo.env}; every one has a default:
#   HAMS_WRT_BASE   (default $HOME/agent_work/wrt-repo)  clone, scratch and output live under it
#   HAMS_WRT_URL    (default git@github.com:BrucePerens/hams_open.git)
#   HAMS_WRT_APK_KEY (default $HOME/.secrets/hams-feed-apk.pem)  HAMS_WRT_USIGN_KEY (default $HOME/.secrets/hams-feed-usign.sec)
#   HAMS_WRT_AREDN_NEWEST (default 3) build only the newest N AREDN releases
#   HAMS_WRT_RSYNC  (default unset) rsync destination, e.g. host:/var/lib/hams/packages/
set -eu
[ -f "${HAMS_WRT_ENV:-$HOME/.config/hams-wrt-repo.env}" ] && . "${HAMS_WRT_ENV:-$HOME/.config/hams-wrt-repo.env}"
BASE=${HAMS_WRT_BASE:-$HOME/agent_work/wrt-repo}
APK=${HAMS_WRT_APK_KEY:-$HOME/.secrets/hams-feed-apk.pem}
USIGN=${HAMS_WRT_USIGN_KEY:-$HOME/.secrets/hams-feed-usign.sec}
[ -f "$APK" ] && [ -f "$USIGN" ] || { echo "signing keys missing ($APK, $USIGN): not building" >&2; exit 1; }
# OpenWrt's downloader gives curl 5 s to connect, the name lookup included, and glibc waits 5 s on a dead first nameserver
# before it asks the next: every source download then fails. A 1 s wait reaches the second server in time.
export RES_OPTIONS="${RES_OPTIONS:-timeout:1 attempts:3}"
mkdir -p "$BASE"
if [ -d "$BASE/src/.git" ]; then
    git -C "$BASE/src" fetch -q origin main
    git -C "$BASE/src" reset -q --hard origin/main
else
    git clone -q --depth 1 -b main "${HAMS_WRT_URL:-git@github.com:BrucePerens/hams_open.git}" "$BASE/src"
fi
nice -n 15 python3 "$BASE/src/openwrt/repo/build_repo.py" --src "$BASE/src" --out "$BASE/out" --work "$BASE/work" \
    --apk-key "$APK" --usign-key "$USIGN" ${HAMS_WRT_AREDN_NEWEST:+--aredn-newest "$HAMS_WRT_AREDN_NEWEST"}
install -m 0644 "$BASE/src/openwrt/repo/wrt.sh" "$BASE/out/wrt.sh"
if [ -n "${HAMS_WRT_RSYNC:-}" ]; then
    rsync -a --delete --timeout=60 "$BASE/out/" "$HAMS_WRT_RSYNC"
fi
