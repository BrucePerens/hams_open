#!/bin/bash
# Build the ft8_lib test oracle (MIT, ft8_lib/LICENSE-MIT): ft8_oracle_decode <slot.wav>.
# Test use only; nothing here is part of any product build.  build.sh <out-dir>
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); mkdir -p "$1"
cd "$HERE"
D=ft8_lib
cc -O2 -w -I$D -o "$1/ft8_oracle_decode" decode_cli.c $D/shim.c $D/ft8/constants.c $D/ft8/crc.c \
  $D/ft8/decode.c $D/ft8/encode.c $D/ft8/ldpc.c $D/ft8/message.c $D/ft8/text.c $D/fft/kiss_fft.c \
  $D/fft/kiss_fftr.c $D/common/monitor.c -lm
echo "built $1/ft8_oracle_decode"
