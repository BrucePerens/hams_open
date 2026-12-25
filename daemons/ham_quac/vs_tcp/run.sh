#!/bin/sh
# Every TCP case at once (each in its own namespaces, mostly asleep); one JSON line each in OUT_DIR. Takes as long as the slowest.
out=$1
here=$(dirname "$(readlink -f "$0")")
for bps in 300 1200 9600; do for body in 4096 65536; do
  unshare -Urn python3 -I "$here/tcp_band.py" $bps 0 $body 0 > "$out/$bps-0-$body-0.json" &
  for seed in 1 2 3 4 5; do
    unshare -Urn python3 -I "$here/tcp_band.py" $bps 10 $body $seed > "$out/$bps-10-$body-$seed.json" &
  done
done; done
wait
