#!/bin/bash
# Build WSJT-X's own FST4/FST4W message, code word and tone generator (fst4_vectors) and its simulator (fst4sim), for use ONLY
# as a test oracle (tests/integration/fst4_*.rs). Nothing here is linked into or shipped with product code.
#   build.sh <wsjtx-source-dir> <out-dir>
# Source: git clone https://github.com/WSJTX/wsjtx && git checkout v3.3.0-beta11. Needs gfortran and gcc.
# Output: <out-dir>/fst4_vectors (stdin "0|K1ABC W9XYZ EN34") and <out-dir>/fst4sim (WSJT-X's own simulator, wav files in the cwd).
set -euo pipefail
W=$(cd "$1/lib" && pwd); mkdir -p "$2"; OUT=$(cd "$2" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/obj"; cd "$OUT/obj"
F="-O1 -fno-second-underscore -fallow-argument-mismatch -ffree-line-length-none -fno-range-check -fmax-array-constructor=100000 -w -I$W -I$W/fst4"
for f in hashing crc first_call_tsan chkcall fmtmsg 77bit/packjt77_schema 77bit/packjt77_grammar 77bit/packjt77 \
         77bit/decoder_codec_context hash wavhdr waveform_kernels fst4/get_crc24 fst4/encode240_101 fst4/encode240_74 \
         fst4/genfst4 fst4/gen_fst4wave fst4/lorentzian_fading; do
  gfortran $F -c "$W/$f.f90"
done
gcc -O1 -w -I"$W" -c "$W/wsprd/nhash.c" "$W/gran.c" "$W/lookup3.c" "$W/igray.c" "$HERE/tsan_stub.c"
gfortran $F -c "$W/gfsk_pulse.f90" "$W/ft8/watterson.f90"
gfortran $F -c "$HERE/four2a_stub.f90"
gfortran $F "$HERE/fst4_vectors.f90" ./*.o -o "$OUT/fst4_vectors"
gfortran $F "$W/fst4/fst4sim.f90" ./*.o -o "$OUT/fst4sim"
echo "oracle harness: $OUT/fst4_vectors, $OUT/fst4sim"
