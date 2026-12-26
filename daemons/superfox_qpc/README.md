# superfox_qpc: the SuperFox error correcting code, in the public domain

A Rust implementation of the forward error correction of the FT8 "SuperFox" transmission: a q-ary polar code
(127,50) over 128 symbols. It produces the same symbols as WSJT-X, and it includes a list decoder and a small
receiver. No dependencies. License: CC0 1.0 (`LICENSE`).

**Patents.** CC0 does not license or waive any patent rights (section 4(a) of the license). This code gives you no
rights under anybody's patents.

## Why this exists

WSJT-X's SuperFox mode sends messages over amateur radio using a code whose tables may be used only with WSJT-X unless their author gives written permission. I disapprove of closing a code this way. A way of talking over the amateur bands should be open to anyone who wants to build a station that speaks it, and to improve on it.

So we recovered the code from its transmitted symbols, without reading the tables, wrote our own encoder and decoder, and placed them in the public domain under CC0. How we did it is recorded in the source. Use it for anything.

This is probably all legally moot, since 17 USC 102(b) [and similar law in other nations required by WIPO treaties] would not allow the copyrighting of these code tables in any case.

Bruce Perens, K6BP

Case law behind the 17 USC 102(b) paragraph, for and against: [LEGAL_NOTE.md](LEGAL_NOTE.md). It is not legal advice.

## Using it

```
let symbols = superfox_qpc::encode(&info);          // 50 x 7 bits -> 128 (x[0] is not sent)
let tones = superfox_qpc::tones(&info);             // 151 tone numbers, sync included
let info = superfox_qpc::decode::decode(&probabilities, 256);   // 127 distributions over 128 values
let frame = superfox_qpc::rx::decode_audio(&audio_12k, &Default::default());   // one 15 s period
```

Binaries: `sfdecode FILE.wav...` (12 kHz, 16 bit, mono) and `sfsim` (test signals). The message contents (calls,
reports, text) are another layer and are not in this crate; the 21-bit CRC and symbol order are (`src/crc.rs`).

## How the code was recovered (2026-12-24)

### Who

The work was done by Claude, an AI model (Claude Code), for Bruce Perens K6BP, who decided on a clean room recovery
and a public domain release.

### What was not looked at

The author of this crate never opened, printed, searched or copied any file in WSJT-X's qpc directory (under its superfox sources)
, nor the qpc_*.f90 files beside it, nor superfox_qpc_2.txt, and did not
fetch any of them from the web. Source and data for the tables were never displayed.

One fact for honesty: the coordinating AI session that assigned this work had printed part of the WSJT-X table while
fetching its license notice. It gave none of it to the author of this crate, who did not see it.

### What was looked at

* A short signal and message description written earlier in this repository from WSJT-X sources outside `qpc/`
  (SUPERFOX_SPEC.md, pull request 4582). It states the signal layout,
  the CRC, the symbol order, and that the code is a 128 point polar transform over XOR of symbols with 50
  information positions taken from a table and the first output symbol punctured. It contains no positions.
* File names in WSJT-X's `CMake/` lists; `sfrx.f90`, `sfrx_sub.f90` and `sfoxsim.f90` (to run those programs as
  black boxes; `sfoxsim.f90` shows that the sent symbols are `y(1:127)`); and, by a search of `sftx_sub.f90` alone,
  the declarations and the one call of the encoder, `call qpc_encode(y,xin)`.

The decoder was written from the published literature named in `src/lib.rs`, not from any GPL source. The receiver
was written from the signal description.

### Method

1. `../superfox_qpc_wsjtx_harness/build_wsjtx_oracle.sh` compiles WSJT-X v3.3.0-beta11 (commit
   `d3603460ce6b92aa5e7c4968caf6ab897572f129`), discarding all compiler output, and links our 20 line driver
   `sfqpc_enc.f90` to its encoder: 50 symbols in, 128 out.
2. `tools/recover.py` sends it messages. All zero gives all zero. A message with one nonzero symbol `v` gives `v` on
   a set of places and zero elsewhere, so symbols are only XORed. Applying the polar transform (which is its own
   inverse) to that output leaves exactly one nonzero entry: its index is where that message symbol goes. The indices
   not reached by any of the 50 are frozen. `x[0]` is always zero, so puncturing it loses nothing.

```
git clone --depth 1 --branch v3.3.0-beta11 https://github.com/WSJTX/wsjtx /tmp/wsjtx
../superfox_qpc_wsjtx_harness/build_wsjtx_oracle.sh /tmp/wsjtx /tmp/oracle
tools/recover.py /tmp/oracle/sfqpc_enc --write src/positions.rs --verify 200000
```

### Why the numbers must match

A station can only be understood if it puts exactly these symbols on the air: the positions are a property of the
signal, readable from it by anyone, as above. There is no choice to make in them for an implementation that
interoperates.

### Verification

* 200,000 random messages (seed 20261224): all 128 symbols identical to WSJT-X's compiled encoder.
* WSJT-X's receiver `sfrx` decodes signals made by this crate, and `sfdecode` decodes signals made by WSJT-X's
  generator `sfoxsim` (below).

## Benchmark against WSJT-X

Measured 2026-12-24 against `sfrx`, the command line form of WSJT-X v3.3.0-beta11's SuperFox receiver, built from
the official source. Both programs read the **same WAV file** of one 15 s period, one straight after the other, in
alternating order. This compares whole receivers. All signals but the last table are simulated by this crate
(`src/sim.rs`); none are off air recordings.

* **SNR** is mean signal power over noise power in 2500 Hz (WSJT-X's convention).
* Signals: random messages, sync tone 750 +- 5 Hz, start +- 0.5 s unless stated; both search 750 +- 10 Hz. `1,0.5`
  is two equal Rayleigh fading paths, 1 ms apart, 0.5 Hz Doppler spread.
* Success for `sfrx` is printing the same message lines as for that message unimpaired; for us, all 50 symbols right.
* The receiver's parameters were chosen on seeds below 1,000,000. The tables use seeds from 2.2e9, first used after
  the receiver was frozen. Two earlier held out runs (seeds from 1.1e9 and 2.1e9) led to changes; the second showed
  WSJT-X far ahead on the disturbed channel `7,10` (97.5% against 78.5% at -8 dB), which the neighbouring tone
  energies (`Energies::smeared`) fixed.
* CPU is user plus system time, mean per period, on a 16 core, 32 thread machine at a load average of about 60 to 80.
  Compare the two columns with each other; the absolute values are inflated by the load.
* In the code decoder table each receiver's own demodulator still turns audio into probabilities, so it is not a
  comparison of the two polar decoders alone: `sfrx` cannot be handed probabilities without reading code that this
  work did not read.

### Noise and fading

| channel | SNR dB | trials | WSJT-X | ours | only ours / only WSJT-X | CPU s WSJT-X / ours |
|---|---|---|---|---|---|---|
| awgn | -16 | 300 | 97.7% | 100.0% | 7 / 0 | 0.17 / 0.12 |
| awgn | -16.5 | 300 | 78.7% | 100.0% | 64 / 0 | 0.88 / 0.14 |
| awgn | -17 | 300 | 30.7% | 93.7% | 189 / 0 | 2.66 / 0.53 |
| awgn | -17.5 | 300 | 2.7% | 55.3% | 158 / 0 | 4.09 / 2.03 |
| awgn | -18 | 300 | 0.0% | 12.7% | 38 / 0 | 4.38 / 3.56 |
| 1,0.5 | -13 | 300 | 96.7% | 99.7% | 9 / 0 | 0.23 / 0.14 |
| 1,0.5 | -14 | 300 | 82.3% | 96.0% | 41 / 0 | 0.81 / 0.28 |
| 1,0.5 | -15 | 300 | 55.3% | 79.3% | 72 / 0 | 1.98 / 0.98 |
| 1,0.5 | -16 | 300 | 25.0% | 50.0% | 75 / 0 | 3.28 / 2.17 |
| 1,0.5 | -17 | 300 | 5.0% | 17.7% | 38 / 0 | 3.92 / 3.11 |
| 2,1 | -13 | 300 | 96.3% | 99.7% | 10 / 0 | 0.24 / 0.14 |
| 2,1 | -14 | 300 | 86.0% | 96.0% | 30 / 0 | 0.62 / 0.28 |
| 2,1 | -15 | 300 | 52.7% | 82.7% | 90 / 0 | 1.97 / 0.81 |
| 2,1 | -16 | 300 | 16.0% | 48.7% | 98 / 0 | 3.29 / 1.92 |
| 2,1 | -17 | 300 | 3.0% | 13.3% | 31 / 0 | 3.96 / 3.32 |
| 0,0.1 | -12 | 300 | 77.3% | 86.3% | 27 / 0 | 0.96 / 0.62 |
| 0,0.1 | -14 | 300 | 53.3% | 68.0% | 44 / 0 | 1.90 / 1.27 |
| 0,0.1 | -16 | 300 | 26.3% | 38.3% | 36 / 0 | 2.86 / 2.21 |
| 0.5,0.1 | -12 | 300 | 87.7% | 92.3% | 14 / 0 | 0.61 / 0.42 |
| 0.5,0.1 | -14 | 300 | 62.0% | 74.7% | 39 / 1 | 1.68 / 1.04 |
| 0.5,0.1 | -16 | 300 | 30.7% | 42.7% | 36 / 0 | 2.83 / 2.10 |
| 4,2 | -12 | 300 | 100.0% | 100.0% | 0 / 0 | 0.10 / 0.12 |
| 4,2 | -14 | 300 | 87.3% | 99.3% | 36 / 0 | 0.60 / 0.17 |
| 4,2 | -16 | 300 | 11.7% | 40.0% | 85 / 0 | 4.00 / 2.70 |
| 7,10 | -8 | 300 | 98.0% | 99.7% | 5 / 0 | 0.28 / 0.20 |
| 7,10 | -10 | 300 | 93.0% | 99.0% | 20 / 2 | 0.53 / 0.25 |
| 7,10 | -12 | 300 | 38.7% | 97.0% | 175 / 0 | 1.77 / 0.49 |
| 0,5 | -12 | 300 | 98.7% | 100.0% | 4 / 0 | 0.14 / 0.12 |
| 0,5 | -13 | 300 | 94.3% | 100.0% | 17 / 0 | 0.28 / 0.12 |
| 0,5 | -14 | 300 | 63.7% | 97.7% | 102 / 0 | 1.55 / 0.30 |

### Steady carriers (`N,DB`: N carriers anywhere in 500 to 2700 Hz, each DB above the SuperFox signal)

| carriers | SNR dB | trials | WSJT-X | ours | only ours / only WSJT-X | CPU s WSJT-X / ours |
|---|---|---|---|---|---|---|
| 1,0 | -14 | 300 | 99.7% | 99.7% | 0 / 0 | 0.09 / 0.11 |
| 1,0 | -16 | 300 | 88.3% | 99.3% | 33 / 0 | 0.45 / 0.14 |
| 1,20 | -14 | 300 | 99.3% | 99.7% | 1 / 0 | 0.12 / 0.17 |
| 1,20 | -16 | 300 | 96.7% | 99.7% | 9 / 0 | 0.23 / 0.16 |
| 1,30 | -14 | 300 | 98.7% | 100.0% | 4 / 0 | 0.16 / 0.17 |
| 1,30 | -16 | 300 | 89.3% | 99.7% | 31 / 0 | 0.51 / 0.18 |
| 1,40 | -14 | 300 | 81.3% | 99.3% | 54 / 0 | 0.82 / 0.16 |
| 1,40 | -16 | 300 | 70.3% | 99.3% | 87 / 0 | 1.28 / 0.16 |
| 3,20 | -14 | 300 | 58.0% | 97.7% | 121 / 2 | 1.76 / 0.30 |
| 3,20 | -16 | 300 | 37.3% | 97.0% | 179 / 0 | 2.44 / 0.30 |
| 8,20 | -14 | 300 | 1.3% | 97.0% | 287 / 0 | 3.83 / 0.50 |
| 8,20 | -16 | 300 | 1.0% | 94.0% | 279 / 0 | 3.78 / 0.60 |

### Overlapping FT8 (`N,DB`: N FT8 transmissions between 50 Hz below the sync tone and the top of the signal, each DB above it)

| FT8 | SNR dB | trials | WSJT-X | ours | only ours / only WSJT-X | CPU s WSJT-X / ours |
|---|---|---|---|---|---|---|
| 1,0 | -12 | 300 | 100.0% | 100.0% | 0 / 0 | 0.10 / 0.12 |
| 1,0 | -14 | 300 | 100.0% | 100.0% | 0 / 0 | 0.09 / 0.12 |
| 1,10 | -12 | 300 | 96.3% | 96.3% | 0 / 0 | 0.11 / 0.26 |
| 1,10 | -14 | 300 | 96.3% | 96.3% | 0 / 0 | 0.11 / 0.26 |
| 1,20 | -12 | 300 | 96.0% | 96.7% | 2 / 0 | 0.14 / 0.43 |
| 1,20 | -14 | 300 | 94.3% | 96.3% | 6 / 0 | 0.21 / 0.44 |
| 1,30 | -12 | 300 | 1.0% | 94.7% | 281 / 0 | 3.96 / 0.66 |
| 1,30 | -14 | 300 | 1.0% | 94.0% | 279 / 0 | 4.00 / 0.67 |
| 3,10 | -12 | 300 | 0.0% | 87.0% | 261 / 0 | 3.68 / 0.62 |
| 3,10 | -14 | 300 | 0.0% | 87.3% | 262 / 0 | 3.66 / 0.59 |
| 3,20 | -12 | 300 | 0.0% | 83.7% | 251 / 0 | 3.52 / 1.01 |
| 3,20 | -14 | 300 | 0.0% | 69.3% | 208 / 0 | 3.55 / 1.56 |
| 8,10 | -12 | 300 | 0.0% | 72.3% | 217 / 0 | 3.09 / 1.25 |
| 8,10 | -14 | 300 | 0.0% | 24.0% | 72 / 0 | 2.92 / 2.67 |
| 20,5 | -12 | 300 | 0.0% | 0.7% | 2 / 0 | 2.75 / 3.86 |
| 20,5 | -14 | 300 | 0.0% | 0.0% | 0 / 0 | 2.85 / 4.10 |

### Overlapping FT8 that fades as well (1 ms, 0.5 Hz)

| case | SNR dB | trials | WSJT-X | ours | only ours / only WSJT-X | CPU s WSJT-X / ours |
|---|---|---|---|---|---|---|
| awgn 3,10 fading FT8 | -12 | 300 | 0.3% | 89.0% | 266 / 0 | 3.94 / 0.54 |
| awgn 3,10 fading FT8 | -14 | 300 | 0.0% | 89.0% | 267 / 0 | 3.72 / 0.52 |
| awgn 8,10 fading FT8 | -12 | 300 | 0.0% | 73.0% | 219 / 0 | 3.26 / 1.21 |
| awgn 8,10 fading FT8 | -14 | 300 | 0.0% | 45.3% | 136 / 0 | 3.26 / 2.45 |
| 2,1 3,10 fading FT8 | -11 | 300 | 0.0% | 85.3% | 256 / 0 | 3.71 / 0.69 |
| 2,1 3,10 fading FT8 | -13 | 300 | 0.0% | 77.7% | 233 / 0 | 3.73 / 1.06 |

### Frequency and time offsets and drift (drift: linear change over the transmission, Hz)

| case | SNR dB | trials | WSJT-X | ours | only ours / only WSJT-X | CPU s WSJT-X / ours |
|---|---|---|---|---|---|---|
| awgn --drift=2 | -15 | 300 | 99.7% | 100.0% | 1 / 0 | 0.11 / 0.11 |
| awgn --drift=2 | -17 | 300 | 18.0% | 93.0% | 225 / 0 | 3.09 / 0.53 |
| awgn --drift=4 | -15 | 300 | 97.7% | 100.0% | 7 / 0 | 0.20 / 0.12 |
| awgn --drift=4 | -17 | 300 | 12.3% | 87.0% | 224 / 0 | 3.47 / 0.75 |
| awgn --drift=8 | -15 | 300 | 74.7% | 100.0% | 76 / 0 | 1.12 / 0.11 |
| awgn --drift=8 | -17 | 300 | 0.3% | 74.0% | 221 / 0 | 3.85 / 1.18 |
| awgn --drift=12 | -15 | 300 | 34.3% | 100.0% | 197 / 0 | 2.76 / 0.14 |
| awgn --drift=12 | -17 | 300 | 0.0% | 41.3% | 124 / 0 | 4.08 / 2.33 |
| awgn --foff=9.5 | -16 | 300 | 97.7% | 100.0% | 7 / 0 | 0.21 / 0.12 |
| awgn --toff=1.0 | -16 | 300 | 96.0% | 100.0% | 12 / 0 | 0.24 / 0.12 |
| 2,1 --drift=4 --foff=9.5 --toff=1.0 | -14 | 300 | 75.0% | 96.3% | 64 / 0 | 1.15 / 0.32 |

### The code decoders, as nearly alone as a black box allows: strong signal (-8 dB), N of the 127 data symbols sent as a wrong tone (errors) or not sent (erasures)

| damage | SNR dB | trials | WSJT-X | ours | only ours / only WSJT-X | CPU s WSJT-X / ours |
|---|---|---|---|---|---|---|
| 25 errors | -8 | 300 | 99.7% | 100.0% | 1 / 0 | 0.13 / 0.12 |
| 30 errors | -8 | 300 | 99.0% | 99.7% | 2 / 0 | 0.18 / 0.15 |
| 34 errors | -8 | 300 | 95.3% | 98.0% | 10 / 2 | 0.38 / 0.28 |
| 38 errors | -8 | 300 | 89.3% | 92.7% | 22 / 12 | 0.58 / 0.55 |
| 42 errors | -8 | 300 | 69.0% | 72.7% | 37 / 26 | 1.34 / 1.41 |
| 45 erasures | -8 | 300 | 99.3% | 100.0% | 2 / 0 | 0.12 / 0.11 |
| 55 erasures | -8 | 300 | 91.0% | 99.3% | 25 / 0 | 0.46 / 0.23 |
| 60 erasures | -8 | 300 | 71.3% | 96.0% | 76 / 2 | 1.27 / 0.56 |
| 65 erasures | -8 | 300 | 51.0% | 85.0% | 105 / 3 | 2.08 / 1.11 |
| 70 erasures | -8 | 300 | 12.0% | 49.7% | 121 / 8 | 3.60 / 2.43 |

### Signals, noise and channel simulator all from WSJT-X (`sfoxsim`; one fixed message)

`sfoxsim` makes the same noise every run, so these files are not held out; parameters were not chosen on them.

| channel | SNR dB | files | WSJT-X decodes | ours decodes |
|---|---|---|---|---|
| AW | -16 | 500 | 480 | 500 |
| AW | -17 | 500 | 167 | 474 |
| MM | -15 | 300 | 204 | 288 |
| MM | -13 | 300 | 298 | 300 |

### False decodes and remaining losses

* **Ours printed 2 wrong messages in about 27,000 periods holding a signal** (`1,0.5` at -15 dB and `7,10` at -8 dB);
  WSJT-X printed none. Both passed the CRC and the energy test with high scores. The first also happens with the
  receiver as it was before the interference work. The second is from the drift and interference attempts: a list
  decoder tries thousands of words on a frame that resists, and each has about one chance in two million of passing
  the CRC. **Not fixed.**
* No false decodes by either on 3000 periods of noise, 3000 of right sync tones with random data, and 1500 each of
  both with three FT8 stations or three carriers.
* Ours used **more CPU** than WSJT-X with a single FT8 station overlapping (about 0.26 to 0.44 s against 0.11 to
  0.21 s), with twenty (about 4 s against 2.8 s), slightly more on noise with FT8 (0.79 s against 0.63 s) and a little
  more on several strong, clean signals (hundredths of a second).
* With twenty FT8 stations 5 dB above the signal neither receiver decodes usefully (ours 2 of 600, WSJT-X 0).
* Some single periods are decoded by WSJT-X and not by us, chiefly in the symbol error test (at 42 errors, 26 periods
  only by WSJT-X and 37 only by ours).

Not measured: off air recordings; sound card clock error; other wide modes than FT8; the WSJT-X desktop program,
whose settings and prior knowledge may differ from `sfrx`.

### Running it again

```
../superfox_qpc_wsjtx_harness/build_wsjtx_oracle.sh /tmp/wsjtx /tmp/oracle
cargo build --release
../superfox_qpc_wsjtx_harness/heldout.sh /tmp/oracle target/release /tmp/work      # about 5 hours on a loaded machine
```

## Reference

### `polar_transform(v)` (src/lib.rs)

[@ANCHOR: superfox_qpc_polar_transform]

Argument `v`: 128 symbols, changed in place. No return value, no errors. Replaces `v[j]` by the XOR of `v[i]` over every index `i` whose one bits are all one bits of `j`. It is linear over XOR and is its own inverse, which the decoder and `recover.py` rely on. Pure, no locks, no allocation.

### `encode(info) -> [u8; 128]` (src/lib.rs)

[@ANCHOR: superfox_qpc_encode]

Argument `info`: the 50 information symbols, message order; bit 7 of each is discarded. Returns all 128 code symbols, of which `[0]` is always zero and is never sent. No errors. Pure. Puts `info[k]` at `INFO_POSITIONS[k]`, zeros elsewhere, and applies the polar transform.

### `tones(info) -> [u8; 151]` (src/lib.rs)

[@ANCHOR: superfox_qpc_tones]

Argument `info`: as for `encode`. Returns the tone number, 0 to 128, of each transmitted symbol in order: 0 at the 24 sync positions, otherwise the next code symbol plus one. No errors. Pure. It makes numbers only; nothing here can key a transmitter.

### `mix(a, b, c)` (src/crc.rs)

[@ANCHOR: superfox_qpc_lookup3_mix]

The mixing step of Bob Jenkins' public domain lookup3 hash, applied in place to its three 32 bit words between blocks of twelve bytes. All arithmetic wraps. No return value and no errors; used only by `hashlittle`.

### `finish(a, b, c) -> u32` (src/crc.rs)

[@ANCHOR: superfox_qpc_lookup3_finish]

The final scrambling step of lookup3: takes the three state words after the last block has been added and returns the hash value. All arithmetic wraps. Pure, no errors; used only by `hashlittle`.

### `hashlittle(data, initval) -> u32` (src/crc.rs)

[@ANCHOR: superfox_qpc_hashlittle]

lookup3's `hashlittle`, reading bytes little endian, for any length including zero. `data` is the bytes to hash and `initval` the caller's starting value. Returns the 32 bit hash. Pure, no errors, no alignment requirements.

### `crc21(payload) -> u32` (src/crc.rs)

[@ANCHOR: superfox_qpc_crc21]

Argument: the 47 payload symbols, each 0 to 127, in message bit order. Returns the low 21 bits of `hashlittle(payload, 571)`, the check SuperFox sends. Pure, no errors.

### `info_from_payload(payload) -> [u8; 50]` (src/crc.rs)

[@ANCHOR: superfox_qpc_info_from_payload]

Builds the information symbols: CRC bits 0..7, 7..14 and 14..21 in places 0 to 2, then the payload from its last symbol to its first. Input symbols are 0 to 127. Pure, no errors.

### `check(info) -> Option<[u8; 47]>` (src/crc.rs)

[@ANCHOR: superfox_qpc_crc_check]

Takes 50 information symbols, puts the payload back in message order and recomputes the CRC. Returns the payload when all three CRC symbols agree, `None` otherwise. A random word passes with probability about 2^-21. Pure.

### `type Dist = [f32; 128]` (src/decode.rs)

[@ANCHOR: superfox_qpc_dist]

One code symbol's distribution: element `v` is proportional to the likelihood that the symbol sent was `v`. Values are non-negative; any positive scale is accepted on input. Inside the decoder they are normalised to sum to one and floored at 1e-20.

### `wht(v)` (src/decode.rs)

[@ANCHOR: superfox_qpc_wht]

In place Walsh-Hadamard transform of 128 values, unnormalised. Transforming two distributions, multiplying them element by element and transforming again gives their XOR convolution times 128. No errors; no allocation.

### `normalize(v)` (src/decode.rs)

[@ANCHOR: superfox_qpc_normalize]

Scales a distribution to sum to one and raises every element to at least 1e-20, so that logarithms stay finite and rounding noise from the transform cannot go negative. A vector whose sum is not positive becomes uniform.

### `struct Survivor` (src/decode.rs)

[@ANCHOR: superfox_qpc_survivor]

| field | meaning |
|---|---|
| `parent` | index of the input path this one grew from |
| `x` | the node's decided codeword, `len` symbols |
| `metric` | natural log of the path's probability so far |

Owned by the recursion step that made it and dropped when its parent node has combined it.

### `struct Decoder` (src/decode.rs)

[@ANCHOR: superfox_qpc_decoder]

| field | meaning |
|---|---|
| `list` | most paths kept at an information symbol, at least 1 |
| `info` | for each of the 128 `u` indices, whether it carries information (else it is zero) |

Built afresh for every `list_decode` call and never changed.

### `Decoder::node(offset, len, paths, metrics) -> Vec<Survivor>` (src/decode.rs)

[@ANCHOR: superfox_qpc_decoder_node]

Decodes the subtree for `u[offset..offset+len]` (`len` a power of two). `paths[p]` holds `len` distributions seen by path `p`, `metrics[p]` its log probability. Returns at most `list` survivors, each naming its parent path. Recursive, depth 7; allocates per node; no locks. Ties are broken by path and symbol number, so results are deterministic.

### `list_decode(channel, list) -> Vec<[u8; 50]>` (src/decode.rs)

[@ANCHOR: superfox_qpc_list_decode]

`channel`: exactly 127 distributions, one per sent code symbol (panics otherwise). `list`: paths kept, 0 treated as 1. Returns up to `list` candidate information words, most probable first, without any CRC test. Time grows about in proportion to `list`. Pure and deterministic.

### `decode(channel, list) -> Option<[u8; 50]>` (src/decode.rs)

[@ANCHOR: superfox_qpc_decode]

Runs `list_decode` and returns the most probable candidate whose CRC is right, or `None`. Same arguments and panic. Each candidate examined risks a false accept of about 2^-21, so a large list on pure noise should be backed by an energy test, as `decode_audio` does.

### `struct Config` (src/rx.rs)

[@ANCHOR: superfox_qpc_config]

| field | type, unit | meaning | default |
|---|---|---|---|
| `f0` | f32, Hz | expected sync tone frequency | 750 |
| `ftol` | f32, Hz | search half width | 10 |
| `max_list` | usize | largest list tried | 256 |
| `min_score` | f32, noise energies | acceptance threshold | 3.2 |

Plain copyable value with no invariants beyond positive numbers; not serialised.

### `Config::default()` (src/rx.rs)

[@ANCHOR: superfox_qpc_config_default]

Returns the values in the table of `struct Config`, which are the ones every benchmark figure in this file was measured with. No arguments, no errors.

### `struct Decoded` (src/rx.rs)

[@ANCHOR: superfox_qpc_decoded]

| field | meaning |
|---|---|
| `info` | the 50 information symbols |
| `payload` | the 47 payload symbols, message order |
| `freq` | sync tone frequency used, Hz |
| `dt` | start of symbol 1, seconds after the nominal 0.5 s |
| `score` | mean energy of the word's tones in noise units |

Returned by value; `info` always passes the CRC.

### `fft(re, im)` (src/rx.rs)

[@ANCHOR: superfox_qpc_fft]

In place radix 2 complex fast Fourier transform, forward sign, unnormalised. Both slices have the same power of two length. No return value. Twiddle factors are computed as it goes; no allocation.

### `spectrum(audio, start, freq, size) -> (re, im)` (src/rx.rs)

[@ANCHOR: superfox_qpc_spectrum]

Mixes the 1024 samples beginning at `start` (which may lie outside the recording; missing samples are zero) down by `freq` Hz, pads with zeros to `size` (a power of two, at least 1024) and transforms. Bin `k` is then `freq + k * 12000 / size`.

### `tone_energy(audio, start, freq) -> f32` (src/rx.rs)

[@ANCHOR: superfox_qpc_tone_energy]

Energy of the single frequency `freq` (Hz) over the 1024 samples beginning at `start`, computed directly in double precision. Samples outside the recording count as zero. Pure, no errors.

### `frame_energies(audio, start, freqs) -> Vec<f32>` (src/rx.rs)

[@ANCHOR: superfox_qpc_frame_energies]

`tone_energy` for a whole list of frequencies, eight side by side in single precision so that the compiler can use vector instructions. Returns one energy per frequency in the order given. Used by the coarse sync search only.

### `symbol_freq(freq, drift, n) -> f32` (src/rx.rs)

[@ANCHOR: superfox_qpc_symbol_freq]

The sync tone frequency during symbol `n` (0 to 150) of a transmission centred on `freq` Hz that drifts linearly by `drift` Hz. Pure.

### `sync_score(audio, start, freq, drift) -> f32` (src/rx.rs)

[@ANCHOR: superfox_qpc_sync_score]

Sum over the 24 sync symbols of the energy at `freq` Hz, for a transmission whose first symbol starts at sample `start` and whose frequency moves `drift` Hz over the frame. Larger is more likely. Pure; used to refine candidates.

### `struct Candidate` (src/rx.rs)

[@ANCHOR: superfox_qpc_candidate]

| field | meaning |
|---|---|
| `start` | sample at which symbol 1 starts, may be negative |
| `freq` | sync tone frequency, Hz |
| `sync` | summed sync tone energy, raw units, comparable only within one recording |

A copyable value made by `find_sync`.

### `find_sync(audio, cfg, count) -> Vec<Candidate>` (src/rx.rs)

[@ANCHOR: superfox_qpc_find_sync]

Searches starts from 1.1 s early to 1.5 s late in steps of 128 samples and frequencies `cfg.f0 +- cfg.ftol` in eighths of a tone spacing, keeps up to `count` distinct peaks, refines each twice and returns them strongest first. `audio` is one 12 kHz period in any scale.

### `find_drift(audio, candidate) -> (freq, drift)` (src/rx.rs)

[@ANCHOR: superfox_qpc_find_drift]

Tries drifts of -10 to 10 Hz in 1 Hz steps, with the centre frequency within 0.8 Hz of the candidate's, and returns the pair under which the sync tones carry the most energy.

### `remove_carriers(audio) -> Cow<[f32]>` (src/rx.rs)

[@ANCHOR: superfox_qpc_remove_carriers]

Looks for frequencies whose median energy over the recording's 1024 sample blocks is more than 30 times the noise: a steady carrier, never a SuperFox tone, which is present in few blocks. Each (at most 8, strongest first) has its frequency refined and is subtracted. Returns the input itself when there is none. No errors. Carriers below the threshold are left to the column scaling of `energies`.

### `subtract_tone(audio, freq)` (src/rx.rs)

[@ANCHOR: superfox_qpc_subtract_tone]

Removes from each 1024 sample block, in place, the least squares fit of a sinusoid of `freq` Hz with its own amplitude and phase. No errors.

### `struct Energies` (src/rx.rs)

[@ANCHOR: superfox_qpc_energies_struct]

| field | meaning |
|---|---|
| `e` | 151 rows (symbols) of 129 energies (tones; tone 0 is sync), each divided by the noise energy per bin |
| `other` | for each of the 129 tones, the `Interference` found in its column (none for tone 0) |

Owned by the caller, built by `energies`, never changed afterwards.

### `struct Interference` (src/rx.rs)

[@ANCHOR: superfox_qpc_interference]

What one tone's column holds besides noise: other signals present in a fraction `p` of the symbols with mean energy `a` (noise units). Found by counting the symbols above 5 that noise and the wanted signal (at most 3.5 percent of them) do not explain. An overlapping FT8 station or a carrier gives a large `p`; a clean column gives zero.

### `Interference::excess(e) -> f32` (src/rx.rs)

[@ANCHOR: superfox_qpc_interference_excess]

Natural logarithm of how much likelier the energy `e` is in that column, `(1 - p) exp(-e) + (p / a) exp(-e / a)`, than in noise alone, `exp(-e)`. Exactly zero when `p` is zero. The likelihoods and the score subtract it, so a loud tone means little where loud tones are common.

### `Energies::smeared(weight) -> Energies` (src/rx.rs)

[@ANCHOR: superfox_qpc_energies_smeared]

For a channel whose Doppler spread puts the signal into the neighbouring tones: adds `weight` times each neighbour to every data tone and divides by `1 + 2 weight`, so that noise still averages one. Interference estimates are dropped, since such a signal looks like interference to them. Tone 0 is unchanged.

### `energies(audio, start, freq, drift) -> Energies` (src/rx.rs)

[@ANCHOR: superfox_qpc_energies]

Measures every tone of every symbol for a transmission starting at sample `start` with its sync tone at `freq` Hz in the middle of the frame, moving `drift` Hz from start to end. The noise energy is one value for the frame, the median of all bins divided by ln 2. A column whose own median is more than 1.8 times that is scaled down to it, and each column's `Interference` is estimated. No errors.

### `enum Model` (src/rx.rs)

[@ANCHOR: superfox_qpc_model]

| variant | likelihood of a bin with normalised energy E at signal energy S |
|---|---|
| `Steady` | I0(2 sqrt(E S)) |
| `Rayleigh` | exp(E S / (1 + S)) |
| `Tracked` | geometric mean of the two, with S following the sync symbols around each symbol |

### `ln_i0(z) -> f32` (src/rx.rs)

[@ANCHOR: superfox_qpc_ln_i0]

Natural logarithm of the modified Bessel function I0 for `z >= 0`, from the polynomial approximations 9.8.1 and 9.8.2 of Abramowitz and Stegun. Pure; no errors.

### `channel_probabilities(energies, model) -> Vec<Dist>` (src/rx.rs)

[@ANCHOR: superfox_qpc_channel_probabilities]

Returns 127 distributions, one per code symbol, scaled so the largest element of each is 1. The signal energy is estimated from the sync symbols (at least 0.3 in noise units). See `enum Model` for the formulas; `Interference::excess` of each tone is subtracted from its logarithm. Pure.

### `score(energies, info) -> f32` (src/rx.rs)

[@ANCHOR: superfox_qpc_score]

Re-encodes `info` and returns the mean normalised energy of the 127 tones that word would have sent, each less its column's `Interference::excess` (and not below zero). An arbitrary word in noise gives about 1; a right word gives about 1 plus the signal energy. Pure.

### `accept(energies, model, list, cfg, start, freq) -> Option<Decoded>` (src/rx.rs)

[@ANCHOR: superfox_qpc_accept]

List decodes one set of energies with one model and returns the first word, most probable first, whose CRC is right and whose `score` is at least `cfg.min_score`. `start` and `freq` only go into the result.

### `decode_audio(audio, cfg) -> Option<Decoded>` (src/rx.rs)

[@ANCHOR: superfox_qpc_decode_audio]

The whole receiver for one period. First removes strong carriers. Tries the strongest sync place with a list of 1, then it and the same place with the drift `find_drift` suggests with 8, then up to ten places (nearby, other peaks, and drifts of -3 and 3 Hz) with 32, then six with `cfg.max_list`, with one cheap look at smeared energies (list 32) before the list of 32, and after all of them a last resort of smeared energies with `cfg.max_list`; each with three models, and returns the first word passing the CRC and `cfg.min_score`. Where sync is weak (mean below 2.3) the two large stages are skipped. `None` otherwise. Single threaded; up to a few CPU seconds on a hopeless frame.

### `struct Rng` (src/sim.rs)

[@ANCHOR: superfox_qpc_rng]

| field | meaning |
|---|---|
| `0` | the 64 bit SplitMix state; setting it is seeding |

The same seed always gives the same messages, fading and noise, which makes every benchmark trial repeatable. Not for cryptography.

### `Rng::next_u64() -> u64` (src/sim.rs)

[@ANCHOR: superfox_qpc_rng_next]

Advances the SplitMix64 state and returns the next 64 pseudo random bits. No errors. The sequence is fixed by the seed on every platform, since only wrapping integer arithmetic is used.

### `Rng::uniform() -> f64` (src/sim.rs)

[@ANCHOR: superfox_qpc_rng_uniform]

Returns a pseudo random number uniform in (0, 1], with 53 bits of precision. Zero is excluded so that the Box-Muller logarithm is always finite. Advances the state once.

### `Rng::gauss() -> f64` (src/sim.rs)

[@ANCHOR: superfox_qpc_rng_gauss]

Returns a standard normal deviate (mean 0, variance 1) by the Box-Muller method, using two uniform numbers for each result. Used for noise and for Doppler frequencies.

### `struct Fading` (src/sim.rs)

[@ANCHOR: superfox_qpc_fading]

| field | unit | meaning |
|---|---|---|
| `delay` | seconds | lag of the second path |
| `spread` | Hz | Doppler spread, twice the standard deviation |

Both paths have equal mean power. The mean signal power equals the unfaded one.

### `struct Path` (src/sim.rs)

[@ANCHOR: superfox_qpc_path]

| field | meaning |
|---|---|
| `parts` | 64 pairs of (Doppler frequency in Hz, phase in radians) |

Their sum is one path's complex gain over time, approximately Rayleigh with a Gaussian spectrum and mean squared magnitude one half.

### `Path::new(rng, spread) -> Path` (src/sim.rs)

[@ANCHOR: superfox_qpc_path_new]

Draws the 64 sinusoids of one fading path: frequencies normal with standard deviation `spread / 2` Hz, phases uniform. Consumes numbers from `rng`, so call order matters for reproducibility.

### `Path::gain(t) -> (re, im)` (src/sim.rs)

[@ANCHOR: superfox_qpc_path_gain]

The complex gain of the path at time `t` seconds from the start of the transmission: the normalised sum of its sinusoids. Pure; no errors.

### `erf(x) -> f64` (src/sim.rs)

[@ANCHOR: superfox_qpc_erf]

The error function, by approximation 7.1.26 of Abramowitz and Stegun (error below 2e-7). Used for the Gaussian frequency pulse. Pure.

### `phases(tones, sps, bt, f0, drift) -> Vec<f64>` (src/sim.rs)

[@ANCHOR: superfox_qpc_phases]

Phase in radians at every 12 kHz sample of a Gaussian FSK signal of `sps` samples per symbol, bandwidth time product `bt`, modulation index 1, with tone 0 at `f0` Hz, moving `drift` Hz from the first sample to the last. Returns `tones.len() * sps` values.

### `period(tones, snr_db, f0, dt, fading, rng) -> Vec<i16>` (src/sim.rs)

[@ANCHOR: superfox_qpc_period]

One 15 s period (180000 samples). `tones` None means noise only. The signal starts at `0.5 + dt` s with 1/8 symbol raised cosine ramps and mean power `snr_db` relative to noise in 2500 Hz. `fading` None means a steady signal with a random phase. Noise has unit variance before scaling by 1000. Samples outside the period are dropped. Writes no files.

### `wav(samples) -> Vec<u8>` (src/sim.rs)

[@ANCHOR: superfox_qpc_wav]

Returns a complete mono, 16 bit, 12000 samples per second WAV file image with the plain 44 byte header that WSJT-X's command line receiver expects. No errors.

### `sfsim` (src/bin/sfsim.rs)

[@ANCHOR: superfox_qpc_sfsim]

Command line: `--seed N --snr DB --channel awgn|DELAY_MS,SPREAD_HZ|noise|wrong|carrierDB OUT.wav`, and impairments `--foff HZ`, `--toff S`, `--drift HZ`, `--carriers N,DB`, `--ft8 N,DB`, `--ft8fade`, `--errors N`, `--erasures N` (see `src/bin/sfsim.rs`). Impairments draw from a second generator, so a seed's message, noise and fading stay the same. Writes one period and prints its 50 information symbols, or `none`. Panics with a message on a bad argument or unwritable file.

### `sfdecode` (src/bin/sfdecode.rs)

[@ANCHOR: superfox_qpc_sfdecode]

Command line: `[--f0 HZ] [--ftol HZ] [--list L] [--min-score X] FILE.wav ...`. Prints one line per file, `ok <50 symbols> score= freq= dt=` or `none`. Files must be 16 bit mono 12 kHz with a 44 byte header; anything else panics or decodes nothing.

### `envelope(i, len, sps) -> f64` (src/sim.rs)

[@ANCHOR: superfox_qpc_envelope]

Amplitude factor at sample `i` of a transmission of `len` samples: raised cosine ramps of an eighth of a symbol at both ends, one elsewhere.

### `amplitude(snr_db) -> f64` (src/sim.rs)

[@ANCHOR: superfox_qpc_amplitude]

The sine amplitude that puts a signal `snr_db` above unit variance noise, measured in 2500 Hz.

### `struct Extra` (src/sim.rs)

[@ANCHOR: superfox_qpc_extra]

| field | meaning |
|---|---|
| `drift` | linear frequency change over the transmission, Hz |
| `mute` | symbols during which nothing is sent |

### `Extra::default()` (src/sim.rs)

[@ANCHOR: superfox_qpc_extra_default]

No drift, nothing muted.

### `period_with(tones, snr_db, f0, dt, fading, extra, rng) -> Vec<i16>` (src/sim.rs)

[@ANCHOR: superfox_qpc_period_with]

`period` with the impairments of `Extra`; `period` calls it with the default, and gives the same samples.

### `add_signal(out, phase, env, amp, start, fading, rng)` (src/sim.rs)

[@ANCHOR: superfox_qpc_add_signal]

Adds a transmission to `out` from sample `start` (which may be outside it), with a random phase or through the two path channel.

### `add_ft8(audio, snr_db, freq, dt, fading, rng)` (src/sim.rs)

[@ANCHOR: superfox_qpc_add_ft8]

Adds an FT8 transmission with random data symbols and the standard Costas arrays, lowest tone at `freq` Hz, starting `0.5 + dt` s in. It is interference for tests, not an FT8 encoder: the data is not a codeword.

### `add_carrier(audio, snr_db, freq)` (src/sim.rs)

[@ANCHOR: superfox_qpc_add_carrier]

Adds an interfering steady sine wave of `freq` Hz to 16 bit samples made by `period`, with power `snr_db` relative to
the noise in 2500 Hz; sums outside the 16 bit range are clipped. Used by the interference measurement. No errors.
