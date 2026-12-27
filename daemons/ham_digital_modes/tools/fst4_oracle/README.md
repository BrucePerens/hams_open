# FST4 / FST4W oracle (test only)

`build.sh <wsjtx-source> <out>` builds three programs from the official source (https://github.com/WSJTX/wsjtx, tag v3.3.0-beta11)
with gfortran: `fst4_vectors`, a small harness around WSJT-X's own `genfst4`, and `fst4sim`, WSJT-X's own FST4/FST4W signal
simulator, and `dec/fst4_decode_pcm`, WSJT-X's own FST4/FST4W decoder (its `decode_pcm`) behind a small driver of ours
(`fst4_decode_pcm.f90`: raw little-endian 16-bit file, period, 0/1 for FST4/FST4W, band, receive frequency, tolerance; prints
`message|frequency|dt|snr` per decode). WSJT-X is GPL-3.0: it is read, built and run here and never copied, linked into product code, packaged or installed.

    git clone https://github.com/WSJTX/wsjtx /tmp/wsjtx && git -C /tmp/wsjtx checkout v3.3.0-beta11
    tools/fst4_oracle/build.sh /tmp/wsjtx /tmp/fst4_oracle
    /tmp/fst4_oracle/fst4_vectors < tools/fst4_oracle/messages.txt > tests/fst4_data/oracle_golden.txt

`fst4_vectors` reads lines `W|message` (W = 0 FST4, 1 FST4W) and prints
`message sent | W | message bits (101, or 74 for FST4W) | 240-bit code word | 160 tones`. `tests/fst4_data/oracle_golden.txt` holds
its output for `messages.txt`, and `tests/integration/fst4_*.rs` compare our encoder with it.

`fst4sim "K1ABC W9XYZ EN34" 60 1500 0.0 0 0 1 -20 F` (message, T/R seconds, lowest tone Hz, time offset s, Doppler spread Hz,
delay ms, files, SNR in 2500 Hz, FST4W hint) writes `000000_000001.wav` in the current directory. The fading options need an FFT
and are not available in this build (the FFT is stubbed out). `tests/integration/fst4_oracle.rs` runs it and decodes with our
receiver:

    FST4_ORACLE_DIR=/tmp/fst4_oracle cargo test --release --test integration fst4_oracle -- --nocapture

`our_receiver_reads_fst4sim_signals` decodes `fst4sim`'s wav files with our receiver; `wsjtx_decodes_our_transmissions` writes our
transmissions in noise and has WSJT-X's decoder read them. Without `FST4_ORACLE_DIR` those tests print a notice and pass.

`tests/fst4_data/fst4_15s_k1abc_w9xyz_en34_f1500.i16` is the 115200 signal samples (little-endian 16-bit, 12 kHz, no noise, scaled so
the peak is 32767) of `fst4sim "K1ABC W9XYZ EN34" 15 1500 0.0 0 0 1 99 F`, from sample 6000 (0.5 s) on; `tests/integration/fst4_encode.rs`
compares our audio with it.
