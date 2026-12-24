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

The author of this crate never opened, printed, searched or copied any file in WSJT-X's `lib/superfox/qpc/`
directory, nor the `qpc_*.f90` files beside it in `lib/superfox/`, nor `lib/superfox/superfox_qpc_2.txt`, and did not
fetch any of them from the web. Source and data for the tables were never displayed.

One fact for honesty: the coordinating AI session that assigned this work had printed part of the WSJT-X table while
fetching its license notice. It gave none of it to the author of this crate, who did not see it.

### What was looked at

* A short signal and message description written earlier in this repository from WSJT-X sources outside `qpc/`
  (`daemons/ham_digital_modes/docs/references/SUPERFOX_SPEC.md`, pull request 4582). It states the signal layout,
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

RESULTS_PLACEHOLDER
