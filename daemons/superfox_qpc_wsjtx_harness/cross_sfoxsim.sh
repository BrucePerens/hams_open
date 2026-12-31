#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Cross check with signals, noise and channel simulator that are all WSJT-X's own (sfoxsim), so that nothing of our
# generator is involved.  Channel is one of sfoxsim's names (AW, MM, MD, ...).  Its noise is its own gran().
#   cross_sfoxsim.sh <oracle-dir> <ours-dir> <work-dir> SNR CHANNEL FILES [JOBS]
set -eu
O=$(cd "$1" && pwd); U=$(cd "$2" && pwd); d=$3/cross_$4_$5; mkdir -p "$d/ref"; cd "$d"
"$O/sfoxsim" 0 0 "$5" K1JT 5 2 0 0 "$6" "$4" >/dev/null
(cd ref && "$O/sfoxsim" 0 0 AW K1JT 5 2 0 0 1 -5 >/dev/null)
"$U/sfdecode" ref/*.wav | cut -d' ' -f1-51 > want
"$O/sfrx" 750 10 ref/*.wav | sed -n 's/.*~//p' | sort > want.wsjtx
export O U
one() {
  w=0; o=0
  [ "$("$O/sfrx" 750 10 "$1" | sed -n 's/.*~//p' | sort)" = "$(cat want.wsjtx)" ] && w=1
  [ "$("$U/sfdecode" "$1" | cut -d' ' -f1-51)" = "$(cat want)" ] && o=1
  echo "$w $o"
}
export -f one
ls 0*.wav | xargs -P "${7:-10}" -I{} bash -c 'one {}' | awk -v s="$4" -v c="$5" '{n++; w+=$1; o+=$2} END {print "sfoxsim snr=" s " channel=" c " files=" n " wsjtx=" w " ours=" o}'
