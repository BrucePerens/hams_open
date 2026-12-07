#!/bin/sh
# Install (or remove) hams_flow_inspect on a host: the binary, the nft table file and a service (procd on OpenWrt, systemd elsewhere).
# Usage: install.sh install BINARY      (as root; BINARY from tools/cross_build.sh for the host's architecture)
#        install.sh uninstall
# DESTDIR=/dir stages the files without touching the running system (no modules, no service start); used by the test.
# The table is loaded before the binary starts, and the table has no interface in it until hams-node-fw adds a radio, so a host
# with no RF interface (Turris Omnia, hams1) matches nothing. See docs/RUNBOOK.md and HAM-0023.
set -eu
D=${DESTDIR:-}
HERE=$(cd "$(dirname "$0")" && pwd)
BIN=$D/usr/sbin/hams_flow_inspect
NFT=$D/etc/hams-flow-inspect/hams_inspect.nft
OPENWRT=0
[ -f /etc/openwrt_release ] && OPENWRT=1
[ -n "${FORCE_OPENWRT:-}" ] && OPENWRT=1

case ${1:-} in
install)
	[ $# = 2 ] && [ -f "$2" ] || { echo "usage: $0 install BINARY | uninstall" >&2; exit 2; }
	if [ -z "$D" ]; then
		[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
		command -v nft >/dev/null || { echo "nft is missing" >&2; exit 1; }
		modprobe nfnetlink_queue 2>/dev/null || true
		modprobe nft_queue 2>/dev/null || true
		nft -c -f "$HERE/hams_inspect.nft" || { echo "the kernel cannot take the table: modules nfnetlink_queue and nft_queue are missing (OpenWrt: opkg install kmod-nfnetlink-queue kmod-nft-queue)" >&2; exit 1; }
	fi
	mkdir -p "$D/usr/sbin" "$D/etc/hams-flow-inspect"
	cp "$2" "$BIN" && chmod 0755 "$BIN"
	cp "$HERE/hams_inspect.nft" "$NFT" && chmod 0644 "$NFT"
	if [ $OPENWRT = 1 ]; then
		mkdir -p "$D/etc/init.d"
		cp "$HERE/../../openwrt/hams-node/files/etc/init.d/hams-flow-inspect" "$D/etc/init.d/hams-flow-inspect"
		chmod 0755 "$D/etc/init.d/hams-flow-inspect"
		[ -n "$D" ] || { /etc/init.d/hams-flow-inspect enable; /etc/init.d/hams-flow-inspect restart; }
	else
		mkdir -p "$D/etc/systemd/system"
		cat > "$D/etc/systemd/system/hams-flow-inspect.service" <<'UNIT'
[Unit]
Description=Hams.com RF packet inspector (HAM-0023)
After=network.target

[Service]
ExecStartPre=-/usr/sbin/nft delete table inet hams_inspect
ExecStartPre=/usr/sbin/nft -f /etc/hams-flow-inspect/hams_inspect.nft
ExecStart=/usr/sbin/hams_flow_inspect --queue 97 --counts /run/hams-flow-inspect.counts
ExecStopPost=-/usr/sbin/nft delete table inet hams_inspect
Restart=always
RestartSec=1

[Install]
WantedBy=multi-user.target
UNIT
		[ -n "$D" ] || { systemctl daemon-reload; systemctl enable hams-flow-inspect.service; systemctl restart hams-flow-inspect.service; }
	fi
	;;
uninstall)
	if [ -z "$D" ]; then
		if [ $OPENWRT = 1 ]; then
			/etc/init.d/hams-flow-inspect stop 2>/dev/null || true; /etc/init.d/hams-flow-inspect disable 2>/dev/null || true
		else
			systemctl disable --now hams-flow-inspect.service 2>/dev/null || true
		fi
		nft delete table inet hams_inspect 2>/dev/null || true
	fi
	rm -rf "$D/etc/hams-flow-inspect" "$D/etc/init.d/hams-flow-inspect" "$D/etc/systemd/system/hams-flow-inspect.service" "$BIN"
	[ -z "$D" ] && [ $OPENWRT = 0 ] && systemctl daemon-reload || true
	;;
*)
	echo "usage: $0 install BINARY | uninstall" >&2
	exit 2
	;;
esac
