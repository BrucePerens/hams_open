# JT9 oracle (test only)

`build.sh <wsjtx-source> <out>` builds `jt9_vectors`, a small harness around WSJT-X's own `gen9`, from the official source
(https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11). `jt9_vectors < messages.txt` prints `sent message|type|85 tones` per line;
`tests/fixtures/jt9/tones.txt` holds its output for the messages the encoder tests use. WSJT-X is GPL-3.0: read, built and run here,
never copied into or linked with product code.

`jt9sim` (also built) writes simulated signals to wav files: `jt9sim "K1ABC W9XYZ EN34" 0 1 1 -20 1` (message, frequency span, signals per file,
minutes, SNR in 2500 Hz, files; the one signal is at 1400 Hz). `tests/integration/jt9_oracle.rs` runs it and decodes the wav with our decoder:

    JT9_ORACLE_DIR=/tmp/jt9_oracle cargo test --release --test integration jt9_oracle -- --nocapture

Without `JT9_ORACLE_DIR` the test prints a notice and passes.
