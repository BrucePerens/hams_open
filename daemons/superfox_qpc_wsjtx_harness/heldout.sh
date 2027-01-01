#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# The held-out runs reported in ../superfox_qpc/README.md. Parameters of the receiver were chosen only on seeds below
# 1000000; the seeds here (2.2e9 and up) were not used until the parameters were frozen.
#   heldout.sh <oracle-dir> <ours-dir> <work-dir> [JOBS]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
oracle=$1 ours=$2 work=$3 jobs=${4:-14}
seed=2200000000
# run CHANNEL TRIALS "SNR..." [sfsim options as --option=value]
run() {
  channel=$1 trials=$2 snrs=$3
  shift 3
  extra=()
  for option in "$@"; do extra+=("--sim-arg=$option"); done
  seed=$((seed + 100000))
  # shellcheck disable=SC2086
  nice "$here/bench.py" --oracle "$oracle" --ours "$ours" --work "$work" --jobs "$jobs" --channel "$channel" \
    --trials "$trials" --first-seed "$seed" --snr $snrs "${extra[@]}"
}
# noise and fading
run awgn 300 "-16 -16.5 -17 -17.5 -18"
for c in 1,0.5 2,1; do run "$c" 300 "-13 -14 -15 -16 -17"; done
for c in 0,0.1 0.5,0.1 4,2; do run "$c" 300 "-12 -14 -16"; done
run 7,10 300 "-8 -10 -12"
run 0,5 300 "-12 -13 -14"
# carriers, levels relative to the SuperFox signal
for c in 1,0 1,20 1,30 1,40 3,20 8,20; do run awgn 300 "-14 -16" "--carriers=$c"; done
# overlapping FT8
for c in 1,0 1,10 1,20 1,30 3,10 3,20 8,10 20,5; do run awgn 300 "-12 -14" "--ft8=$c"; done
for c in 3,10 8,10; do run awgn 300 "-12 -14" "--ft8=$c" --ft8fade=; done
run 2,1 300 "-11 -13" --ft8=3,10 --ft8fade=
# offsets and drift
for d in 2 4 8 12; do run awgn 300 "-15 -17" "--drift=$d"; done
run awgn 300 "-16" --foff=9.5
run awgn 300 "-16" --toff=1.0
run 2,1 300 "-14" --drift=4 --foff=9.5 --toff=1.0
# the code decoders under controlled symbol errors and erasures (strong signal, so the other symbols are certain)
for n in 25 30 34 38 42; do run awgn 300 "-8" "--errors=$n"; done
for n in 45 55 60 65 70; do run awgn 300 "-8" "--erasures=$n"; done
# false decodes
run noise 3000 "-12"
run wrong 3000 "-10"
run noise 1500 "-12" --ft8=3,10
run wrong 1500 "-10" --ft8=3,10
run noise 1500 "-12" --carriers=3,20
run wrong 1500 "-10" --carriers=3,20
for c in "-16 AW 500" "-17 AW 500" "-15 MM 300" "-13 MM 300"; do
  # shellcheck disable=SC2086
  nice "$here/cross_sfoxsim.sh" "$oracle" "$ours" "$work" $c "$jobs"
done
