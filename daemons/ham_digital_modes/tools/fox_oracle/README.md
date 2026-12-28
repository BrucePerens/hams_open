# FT8 Fox oracle (test only)

`build.sh <wsjtx-source> <out>` builds `fox_wave` from the official source (https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11)
with gfortran, cmake and ninja: WSJT-X's own `foxgen_for_state` (slots, 48 kHz sum, normalising) and `foxfilt` (band-pass) behind a
small driver of ours (`fox_wave.f90`). WSJT-X is GPL-3.0: it is read, built and run here and never copied, linked into product code,
packaged or installed.

    git clone https://github.com/WSJTX/wsjtx /tmp/wsjtx && git -C /tmp/wsjtx checkout v3.3.0-beta11
    tools/fox_oracle/build.sh /tmp/wsjtx /tmp/fox_oracle
    /tmp/fox_oracle/fox_wave 300 /tmp/out.f32 "K1ABC KH1DX -13" "W9XYZ KH1DX -17"   # raw little-endian float32, 48 kHz

`tests/integration/fox_oracle.rs` compares our `ftx::fox::waveform` with it sample by sample (1, 3 and 5 slots, a type 0.1 message,
several base frequencies):

    FOX_ORACLE_DIR=/tmp/fox_oracle cargo test --release --test integration fox_oracle -- --nocapture

Without `FOX_ORACLE_DIR` the test prints a notice and passes.
