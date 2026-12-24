#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# The held-out run reported in README.md. Parameters of the decoder were chosen only on seeds below 1000000; these
# seeds were not used until the parameters were frozen.
#   heldout.sh <oracle-dir> <ours-dir> <work-dir>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
run() { nice "$here/bench.py" --oracle "$1" --ours "$2" --work "$3" --jobs 14 "${@:4}"; }
run "$@" --channel awgn --snr -16 -16.5 -17 -17.5 -18 -18.5 --trials 600 --first-seed 1100000000
run "$@" --channel 1,0.5 --snr -12 -14 -15 -16 -17 --trials 500 --first-seed 1110000000
run "$@" --channel 2,1 --snr -13 -14 -15 -16 -17 --trials 500 --first-seed 1120000000
run "$@" --channel noise --snr -12 --trials 3000 --first-seed 1130000000
run "$@" --channel wrong --snr -10 --trials 3000 --first-seed 1140000000
for c in "-16 AW 500" "-17 AW 500" "-15 MM 300" "-13 MM 300"; do
  # shellcheck disable=SC2086
  set -- "$1" "$2" "$3"; nice "$here/cross_sfoxsim.sh" "$1" "$2" "$3" $c 14
done
