# JTTY oracle (test only)

`build.sh <wsjtx-source> <out>` builds WSJT-X's own JTTY tools from the official source tree
(https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11 or v3.2.0-rc1) so `tests/integration/jtty_oracle.rs` can
compare our encoder and decoder against them. WSJT-X is GPL-3.0: it is read, built and run here
and never copied, linked into product code, packaged or installed.

    git clone https://github.com/WSJTX/wsjtx /tmp/wsjtx && git -C /tmp/wsjtx checkout v3.3.0-beta11
    tools/jtty_oracle/build.sh /tmp/wsjtx /tmp/jtty_oracle
    JTTY_ORACLE_DIR=/tmp/jtty_oracle/build JTTY_ORACLE_SAMPLE=/tmp/wsjtx/samples/JTTY/261105_101915_567.wav \
        cargo test --release --test integration jtty_oracle:: -- --nocapture

Without `JTTY_ORACLE_DIR` the oracle tests print a notice and pass.

- `sjtty`: WSJT-X simulator, writes a JTTY wav for a message.
- `rjtty`: WSJT-X decoder for wav files.
- `jtty_frames.f90` (ours): prints the 34-bit frames and channel tones of WSJT-X's own packer.
