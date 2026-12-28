# JT9 protocol (own implementation)

Written from reading WSJT-X (v3.3.0-beta11) `lib/gen9.f90`, `entail.f90`, `encode232.f90`, `conv232.f90`, `interleave9.f90`, `jt9sync.f90`,
`jt9sim.f90`, `fast9.f90` and Joe Taylor's published description of JT9 (WSJT-X User Guide). WSJT-X is GPL: read and documented here, never
copied, and run only as a test oracle (`tools/jt9_oracle`). The tables below (the two generator polynomials, the sync positions) are
facts of the protocol, bare numbers being outside copyright (17 USC 102(b)); this file and the code are AGPL-3.0-or-later.

## 1. Overview

The same 72-bit message as JT65 (JT65_SPEC.md section 2) is extended by 31 zero bits, convolutionally encoded (constraint length 32, rate
1/2), interleaved, grouped into 3-bit symbols, Gray coded, and sent as 9-tone FSK on 85 channel symbols: 69 carry data, 16 carry the sync
tone. The decoder is a sequential (Fano) decoder, which is why the long constraint length costs little.

## 2. Convolutional code (shared with JT4)

Input bits: the 72 message bits (twelve 6-bit symbols, most significant bit first) followed by 31 zero bits, 103 in all. A 32-bit shift
register starts at zero. For each input bit `b`: `state = (state << 1) | b` (32 bits); the two output bits are the parity (xor of all bits) of
`state AND P1` then of `state AND P2`, with

    P1 = 0xF2D05351     P2 = 0xE4613C47

The 103 input bits give 206 code bits in the order `p1(0), p2(0), p1(1), p2(1), ...`. (A 207th bit, zero, is appended for JT9 only to make
69 groups of three.)

## 3. Interleave (shared with JT4)

For `i` = 0..255 in order, let `n` be `i` with its 8 bits reversed; every `n <= 205` is appended to the list `J` (so `J` has 206 entries,
`J[0] = 0`). The interleaved sequence is `out[J[i]] = in[i]` for `i` = 0..205.

## 4. Symbols and tones (JT9)

Take the 207 interleaved bits (the last is zero) in groups of three, first bit most significant: 69 values 0..7. Gray code each: `g = v XOR
(v >> 1)`. The tone of a data symbol is `g + 1` (1..8); the tone of a sync symbol is 0. Sync symbols are at these 1-based positions of the 85:

    1, 2, 5, 10, 16, 23, 33, 35, 51, 52, 55, 60, 66, 73, 83, 85

Data symbols fill the other 69 positions in order.

## 5. Audio

Tone frequency is `f0 + tone * baud` Hz, with `baud = 12000 / nsps` and `nsps` samples per symbol at 12 kHz; the tone spacing equals the
symbol rate, so the tones are orthogonal. Phase is continuous. Samples per symbol:

| mode | nsps | baud (Hz) | notes |
|---|---|---|---|
| JT9 (1 min) | 6912 | 1.7361 | 85 symbols = 48.96 s, started 1 s into the minute |
| 2, 5, 10, 30 min | 15360, 40960, 82944, 252000 | | the slow variants of `jt9sim` |
| fast E, F, G, H | 480, 240, 120, 60 | 25, 50, 100, 200 | `60 * 2^(7 - k)`, k = 4..7 |

Fast sub-modes repeat the 85-symbol frame to fill their period; that scheduling is not part of the encoder.

## 6. Decoding

Sync by correlating the 16 sync-tone positions in time and frequency; per symbol, energies of the nine tones give soft bits; a Fano
sequential decoder with the metric of the code's soft decisions recovers the 103 input bits; the first 72 are the message symbols; the 31
tail bits must be zero.

## 7. Test oracle

`tools/jt9_oracle` builds WSJT-X's `gen9` into a command that reads message lines and prints the sent message, its type and the 85 tones
(`tests/fixtures/jt9/tones.txt`).

Reverse oracle: with `WSJTX_JT9` set to WSJT-X's `jt9` program, `tests/integration/jt_reverse_oracle.rs` checks that
it decodes audio made by our transmitter.
