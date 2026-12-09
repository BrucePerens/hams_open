#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Usage: extract.sh DROPBEAR_SRC_DIR OUT.inc  -- copies the in-band certificate code out of the PATCHED common-session.c/session.h, unchanged.
set -eu
src=$1 out=$2
{
	grep -E '^#define HAMS_CERT_MAX ' "$src/src/session.h"
	for fn in 'static int ident_readln' 'static void read_session_identification'; do
		awk -v s="$fn(" 'index($0, s) == 1 && /\{$/ {p=1} p {print} p && /^}/ {exit}' "$src/src/common-session.c"
	done
	# hams_peer_pem .. hams_check_peer (the block after the station-id code)
	awk '/^static char hams_peer_pem/ {p=1} p && /^#endif \/\* HAMS_SSH_NONE \*\// {exit} p {print}' "$src/src/common-session.c"
} > "$out"
for want in ident_readln read_session_identification hams_collect_peer_line hams_put_own_cert hams_check_peer HAMS_CERT_MAX; do
	grep -q "$want" "$out" || { echo "extract.sh: $want not found; patch changed?" >&2; exit 1; }
done
