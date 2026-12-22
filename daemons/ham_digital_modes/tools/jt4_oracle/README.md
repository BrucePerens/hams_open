# JT4 oracle (test only)

`build.sh <wsjtx-source> <out>` builds `jt4_vectors`, a small harness around WSJT-X's own `gen4`, from the official source
(https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11). `jt4_vectors < messages.txt` prints `sent message|type|206 tones` per line;
`tests/fixtures/jt4/tones.txt` holds its output for the messages the encoder tests use. WSJT-X is GPL-3.0: read, built and run here,
never copied into or linked with product code.
