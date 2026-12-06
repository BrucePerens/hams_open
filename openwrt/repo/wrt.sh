#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# hams.com gateway installer for OpenWrt and AREDN routers:   wget -qO- https://hams.com/wrt.sh | sh
# Undo (also removes the feed line and the key):               wget -qO- https://hams.com/wrt.sh | sh -s undo
# It (1) detects OpenWrt or AREDN, the release, the package architecture and apk or opkg, (2) installs the hams.com package key
# and adds the matching feed line, (3) installs the package hams-gateway, which configures everything. Nothing else is changed.
set -eu
BASE=${HAMS_PKG_BASE:-https://hams.com/packages}
R=${HAMS_ROOT:-}

die() { echo "wrt.sh: $*" >&2; exit 1; }

[ -r "$R/etc/openwrt_release" ] || die "this is not an OpenWrt or AREDN router (no /etc/openwrt_release)"
. "$R/etc/openwrt_release"

if command -v apk >/dev/null 2>&1; then
	pm=apk keydir=$R/etc/apk/keys list=$R/etc/apk/repositories.d/hams.list
else
	pm=opkg list=$R/etc/opkg/customfeeds.conf
fi

if [ "${1:-}" = undo ]; then
	if [ "$pm" = apk ]; then
		apk del hams-gateway || true
		rm -f "$list" "$keydir/hams-feed.pem"
	else
		opkg remove --autoremove hams-gateway || true
		sed -i '/^src\/gz hams /d' "$list"
		rm -f "$R"/etc/opkg/keys/hams-*
	fi
	echo "removed hams-gateway, the hams.com feed line and the hams.com key"
	exit 0
fi

# which feed: AREDN release x target, or OpenWrt series x package architecture
aredn=
[ -r "$R/etc/mesh-release" ] && aredn=$(sed -n 's/^\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' "$R/etc/mesh-release" | head -n 1)
if [ -n "$aredn" ]; then
	[ "$pm" = apk ] || die "unsupported AREDN image (no apk)"
	target=$(echo "${DISTRIB_TARGET:-}" | tr / -)
	[ -n "$target" ] || die "cannot read the target of this AREDN node"
	feed=aredn/$aredn/$target
else
	rel=${DISTRIB_RELEASE:-}
	# TurrisOS numbers its own releases; 9.x is built on OpenWrt 24.10
	[ "${DISTRIB_ID:-}" != TurrisOS ] || case $rel in 9.*) rel=24.10.0 ;; esac
	case $rel in
	[0-9]*.[0-9]*.*) series=${rel%.*} ;;
	*) die "unsupported release '${DISTRIB_RELEASE:-unknown}': only released OpenWrt versions are covered" ;;
	esac
	[ -n "${DISTRIB_ARCH:-}" ] || die "cannot read the package architecture"
	feed=openwrt/$series/$DISTRIB_ARCH
fi
url=$BASE/$feed
if [ "$pm" = apk ]; then idx=packages.adb; else idx=Packages.sig; fi
wget -T 30 -qO /dev/null "$url/$idx" || die "no hams.com packages for $feed (unsupported release or architecture)"

mkdir -p "$(dirname "$list")"
if [ "$pm" = apk ]; then
	mkdir -p "$keydir"
	wget -T 30 -qO "$keydir/hams-feed.pem" "$BASE/keys/hams-feed-apk.pem" || die "cannot fetch the package key"
	echo "$url/packages.adb" > "$list"
	apk update
	apk add hams-gateway
	echo "Changed: added $keydir/hams-feed.pem and $list; installed hams-gateway."
else
	mkdir -p "$R/etc/opkg/keys"
	wget -T 30 -qO "$R/etc/opkg/keys/hams-feed.pub" "$BASE/keys/hams-feed-usign.pub" || die "cannot fetch the package key"
	# opkg names a key file by its fingerprint (stock OpenWrt has no od; usign is always there, opkg needs it)
	id=$(usign -F -p "$R/etc/opkg/keys/hams-feed.pub")
	[ -n "$id" ] || die "cannot read the package key fingerprint"
	mv "$R/etc/opkg/keys/hams-feed.pub" "$R/etc/opkg/keys/hams-$id"
	# a second run replaces the feed line instead of adding another
	[ ! -f "$list" ] || sed -i '/^src\/gz hams /d' "$list"
	echo "src/gz hams $url" >> "$list"
	opkg update
	opkg install hams-gateway
	echo "Changed: added /etc/opkg/keys/hams-$id and a 'hams' line in $list; installed hams-gateway."
fi
echo "To undo: wget -qO- https://hams.com/wrt.sh | sh -s undo"
