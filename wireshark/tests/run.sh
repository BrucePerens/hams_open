#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# tshark with every plug-in of this directory loaded on one sample: run.sh SAMPLE [tshark options]. SAMPLE is a name in samples/ or an absolute path.
here=$(cd "$(dirname "$0")/.." && pwd)
sample=$1; shift
case $sample in /*) ;; *) sample=$here/samples/$sample ;; esac
exec tshark -X lua_script:"$here/hams-quac.lua" -X lua_script:"$here/hams-bcast.lua" -X lua_script:"$here/hams-tls-integrity.lua" \
	-X lua_script:"$here/hams-ssh-none.lua" -r "$sample" "$@"
