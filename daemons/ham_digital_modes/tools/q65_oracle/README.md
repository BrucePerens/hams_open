# Q65 oracle (test only)

`build.sh <wsjtx-source> <out>` builds three programs from the official source (https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11)
with gcc, gfortran, cmake and ninja: `q65_vectors`, a small driver around WSJT-X's own `q65_encode` (qra15_65_64_irr_e23; reads lines
of 13 six-bit message symbols, prints the 63 channel symbols), and `q65sim`, WSJT-X's own Q65 signal simulator (its FFT is stubbed
out, so run it without Doppler spread), and `q65_decode_pcm`, WSJT-X's own Q65 decoder (its `decode_pcm`) behind a small driver of ours
(`q65_decode_pcm.f90`: raw little-endian 16-bit file, period, sub-mode 0-4, band, receive frequency, tolerance; prints
`message|frequency|dt|snr|copied` per decode). WSJT-X is GPL-3.0: it is read, built and run here and never copied, linked into product code, packaged or installed.

    git clone https://github.com/WSJTX/wsjtx /tmp/wsjtx && git -C /tmp/wsjtx checkout v3.3.0-beta11
    tools/q65_oracle/build.sh /tmp/wsjtx /tmp/q65_oracle
    echo "1 2 3 4 5 6 7 8 9 10 11 12 13" | /tmp/q65_oracle/q65_vectors

`tests/fixtures/q65/codewords.txt` holds `q65_vectors` output for 16 inputs, and `tests/integration/q65_encode.rs` compares our encoder with it.

`q65sim "K1ABC W9XYZ EN37" A 1500 0 0.3 0 1 60 1 1 -21` (message, sub-mode, tone-0 Hz, Doppler spread, DT s, drift, step, T/R
seconds, signals, files, SNR in 2500 Hz) writes `000000_0000.wav` (`000000_000000.wav` for 15 s) in the current directory.
`tests/integration/q65_oracle.rs` runs it for 15 to 300 s periods and sub-modes A, B, C and decodes the files with our receiver:

    Q65_ORACLE_DIR=/tmp/q65_oracle cargo test --release --test integration q65_oracle -- --nocapture

`wsjtx_decodes_our_transmissions` writes our transmissions in noise and has `q65_decode_pcm` read them.
Without `Q65_ORACLE_DIR` the test prints a notice and passes.
