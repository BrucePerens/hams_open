#!/bin/bash
# Build WSJT-X's own MSK144 message/tone generator into one tiny harness (msk144_frames), for use ONLY
# as a test oracle (tests/integration/msk144_codec.rs, tests/msk144_data). Nothing here is linked into
# or shipped with product code.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11
# Needs gfortran, gcc and libfftw3f. Output: <out-dir>/msk144_frames "MESSAGE", <out-dir>/msk40_frames "<CALL1 CALL2> RPT" [10000+ig] and <out-dir>/msk144sim (WSJT-X's own simulator) and
# <out-dir>/msk144_decode_pcm FILE [MYCALL HISCALL] (WSJT-X's decoder, run on our audio).
set -euo pipefail
W=$(cd "$1/lib" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
cd "$OUT"
F="-O1 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -w -I$W"
for f in hashing crc first_call_tsan chkcall fmtmsg 77bit/packjt77_schema 77bit/packjt77_grammar 77bit/packjt77 \
         77bit/decoder_codec_context genmsk_128_90 encode_128_90 genmsk40 encode_msk40 hash wavhdr makepings; do
  gfortran $F -c "$W/$f.f90"
done
gcc -O1 -w -I"$W" -c "$W/wsprd/nhash.c" "$W/gran.c" "$W/lookup3.c" "$HERE/tsan_stub.c"
gfortran $F "$HERE/msk144_frames.f90" ./*.o -o msk144_frames
gfortran $F "$HERE/msk40_frames.f90" ./*.o -o msk40_frames
gfortran $F "$W/msk144sim.f90" ./*.o -o msk144sim
# WSJT-X's real-time decoder (long and short frames) with its FFTW-based transforms; needs libfftw3f. Its objects
# go in their own directory so that the harnesses above never link them, also on a rebuild.
rm -rf dec; mkdir dec; cp ./*.o ./*.mod dec/; cd dec
for f in fftw3mod timer_module fftw_tsan four2a analytic indexx shell determ polyfit db platanh tweak1 ft8/chkcrc13a msk_spectrum msk144spd msk144sync msk144decodeframe \
         msk144_freq_search msk144signalquality decode128_90 bpdecode128_90 osd128_90 msk40spd msk40sync \
         msk40decodeframe msk40_freq_search bpdecode40 update_msk40_hasharray mskrtd; do
  gfortran $F -I/usr/include -c "$W/$f.f90"
done
gfortran $F "$HERE/msk144_decode_pcm.f90" ./*.o -lfftw3f -o ../msk144_decode_pcm
cd "$OUT"
echo "oracle harness: $OUT/msk144_frames \"MESSAGE\""
