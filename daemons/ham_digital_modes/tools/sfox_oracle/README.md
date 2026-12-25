# SuperFox message oracle (test only)

`build.sh <wsjtx-source> <out>` builds `sfox_pack` from the official source (https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11)
with gfortran, cmake and ninja: WSJT-X's own `sfox_pack_for_state` behind a small driver of ours (`sfox_pack.f90`), printing the
50 information symbols. WSJT-X is GPL-3.0: read, built and run here, never copied, linked into product code or shipped.

    tools/sfox_oracle/build.sh /tmp/wsjtx /tmp/sfox_oracle
    /tmp/sfox_oracle/sfox_pack "KH1DX K1ABC W9XYZ -14" "    123456" 1 ""   # pieces, 4 filler + 6-digit number, MoreCQs, free text

    SFOX_ORACLE_DIR=/tmp/sfox_oracle cargo test --test integration superfox_oracle -- --ignored

The test is `#[ignore]` and fails without `SFOX_ORACLE_DIR`.
