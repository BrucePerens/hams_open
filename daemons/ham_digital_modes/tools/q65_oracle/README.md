# Q65 oracle (test only)

`build.sh <wsjtx-source> <out>` builds a small driver around WSJT-X's own `q65_encode` (qra15_65_64_irr_e23) from the official source
(https://github.com/WSJTX/wsjtx). It reads lines of 13 six-bit message symbols and prints the 63 channel symbols.
`tests/fixtures/q65/codewords.txt` holds its output for 16 inputs, and `tests/integration/q65_encode.rs` compares our encoder with it.
WSJT-X is GPL-3.0: it is read, built and run here and never copied, linked into product code, packaged or installed.

    git clone https://github.com/WSJTX/wsjtx /tmp/wsjtx
    tools/q65_oracle/build.sh /tmp/wsjtx /tmp/q65_vectors
    echo "1 2 3 4 5 6 7 8 9 10 11 12 13" | /tmp/q65_vectors
