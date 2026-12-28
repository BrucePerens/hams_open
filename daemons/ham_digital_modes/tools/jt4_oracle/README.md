# JT4 oracle (test only)

`build.sh <wsjtx-source> <out>` builds `jt4_vectors`, a small harness around WSJT-X's own `gen4`, from the official source
(https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11). `jt4_vectors < messages.txt` prints `sent message|type|206 tones` per line;
`tests/fixtures/jt4/tones.txt` holds its output for the messages the encoder tests use. WSJT-X is GPL-3.0: read, built and run here,
never copied into or linked with product code.

`jt4sim` (also built) writes simulated signals to wav files: `jt4sim "K1ABC W9XYZ EN34" A 1 0 0.0 1 -15` (message, sub-mode, signals per file, Doppler
spread, time offset, files, SNR in 2500 Hz; the one signal is at 1000 Hz). `tests/integration/jt4_oracle.rs` runs it and decodes the wav with our receiver:

    JT4_ORACLE_DIR=/tmp/jt4_oracle cargo test --release --test integration jt4_oracle -- --nocapture

Without `JT4_ORACLE_DIR` the test prints a notice and passes.
