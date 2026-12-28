# JT65 oracle (test only)

`build.sh <wsjtx-source> <out>` builds `jt65_vectors`, a small harness around WSJT-X's own `gen65`, from the official source
(https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11). `jt65_vectors < messages.txt` prints `sent message|type|126 tones` per line;
`tests/fixtures/jt65/tones.txt` holds its output for the messages the encoder tests use. WSJT-X is GPL-3.0: read, built and run here,
never copied into or linked with product code.

`jt65sim` (also built) writes simulated signals to wav files: `jt65sim -n 1 -f 1 -s '\-15' -F 1500 -p -M "K1ABC W9XYZ EN34"`.
`tests/integration/jt65_oracle.rs` runs it and decodes the wav with our decoder:

    JT65_ORACLE_DIR=/tmp/jt65_oracle cargo test --release --test integration jt65_oracle -- --nocapture

Without `JT65_ORACLE_DIR` the test prints a notice and passes.
