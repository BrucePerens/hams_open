# JT4 protocol (own implementation)

Written from reading WSJT-X (v3.3.0-beta11) `lib/gen4.f90`, `encode4.f90`, `interleave4.f90`, `jt4.f90`, `jt4sim.f90` and Joe Taylor's
published description of JT4 (WSJT-X User Guide). WSJT-X is GPL: read and documented here, never copied, and run only as a test oracle
(`tools/jt4_oracle`). The sync table is a fact of the protocol, a bare table of values being outside copyright (17 USC 102(b)); this file
and the code are AGPL-3.0-or-later.

## 1. Overview

JT4 uses the same message packing (JT65_SPEC.md section 2), convolutional code (JT9_SPEC.md section 2, on PR jt9-spec) and interleaver (JT9_SPEC.md section 3)
as JT9, but sends the 206 code bits one per symbol as 4-tone FSK, each symbol also carrying one bit of a fixed sync pattern, so there are
206 channel symbols. It is an EME and microwave mode.

## 2. Symbols

Take the 206 interleaved bits `d[1..206]`. The sync vector `npr[1..207]` is below; symbol `i` uses `npr[i + 1]` (the first value is not sent).

    tone[i] = 2 * d[i] + npr[i + 1]

The data bit is the high bit of the tone and the sync bit the low bit. Exception: when the message (after upper-casing and collapsing blanks, an
` OOO` flag still included) has a `-` at position 9 or later (1-based, the first `-`) and the character after it is `0`, `1`, `2` or `3`
(reports -01 to -39, since `-0n` also starts with 0), the sync is inverted: `tone[i] = 2 * d[i] + (1 - npr[i + 1])`.

`npr` (207 values):

    0,0,0,0,1,1,0,0,0,1,1,0,1,1,0,0,1,0,1,0,0,0,0,0,0,0,1,1,0,0,
    0,0,0,0,0,0,0,0,0,0,1,0,1,1,0,1,1,0,1,0,1,1,1,1,1,0,1,0,0,0,
    1,0,0,1,0,0,1,1,1,1,1,0,0,0,1,0,1,0,0,0,1,1,1,1,0,1,1,0,0,1,
    0,0,0,1,1,0,1,0,1,0,1,0,1,0,1,1,1,1,1,0,1,0,1,0,1,1,0,1,0,1,
    0,1,1,1,0,0,1,0,1,1,0,1,1,1,1,0,0,0,0,1,1,0,1,1,0,0,0,1,1,1,
    0,1,1,1,0,1,1,1,0,0,1,0,0,0,1,1,0,1,1,0,0,1,0,0,0,1,1,1,1,1,
    1,0,0,1,1,0,0,0,0,1,1,0,0,0,1,0,1,1,0,1,1,1,1,0,1,0,1

## 3. Audio

`baud = 12000 / nsps` with `nsps = 12000 / 4.375` samples per symbol (2742.857; the symbol rate is 4.375 Hz). Tone frequency is
`f0 + tone * baud * m` Hz, with `m` = 1, 2, 4, 9, 18, 36, 72 for sub-modes A to G. Phase is continuous. A transmission is 206 symbols,
47.1 s.

## 4. Decoding

Sync by correlating the 206 sync bits (the low bit of each tone); soft bits from the energies of the four tones; a Fano sequential decoder
as for JT9 recovers the 103 input bits; the first 72 are the message symbols.

## 5. Test oracle

`tools/jt4_oracle` builds WSJT-X's `gen4` into a command that prints the sent message, its type and the 206 tones
(`tests/fixtures/jt4/tones.txt`).

Reverse oracle: with `WSJTX_JT9` set to WSJT-X's `jt9` program, `tests/integration/jt_reverse_oracle.rs` checks that
it decodes audio made by our transmitter.
