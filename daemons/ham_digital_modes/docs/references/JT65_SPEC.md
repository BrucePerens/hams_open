# JT65 protocol (own implementation)

Written from reading WSJT-X (v3.3.0-beta11) `lib/gen65.f90`, `packjt.f90`, `interleave63.f90`, `graycode65.f90`, `wrapkarn.c` and Joe Taylor's
published JT65 description (QEX, 2005; WSJT-X User Guide). WSJT-X is GPL: it is read and documented here, never copied, and is run only as
a test oracle (`tools/jt65_oracle`). Numeric tables below (the sync pattern, the callsign and grid base numbers) are facts of the protocol, a
bare table of values being outside copyright (17 USC 102(b)); this file and the code are AGPL-3.0-or-later.

## 1. Overview

A message of 72 bits becomes 12 six-bit symbols, a Reed-Solomon (63,12) code adds 51 parity symbols, the 63 symbols are interleaved and Gray
coded, and sent as 65-tone FSK on 126 channel symbols: 63 carry data, 63 carry the synchronisation tone (a fixed pseudo-random pattern).
A transmission is 126 x 4096/11025 s = 46.8 s, started one second into a UTC minute.

## 2. Message packing (72 bits = 12 symbols)

Three integers: `nc1` (28 bits), `nc2` (28 bits), `ng` (16 bits, of which 15 are used and the top bit marks free text). Symbols, most
significant first:

    s1 = nc1[27:22]   s2 = nc1[21:16]   s3 = nc1[15:10]   s4 = nc1[9:4]
    s5 = nc1[3:0] * 4 + nc2[27:26]
    s6 = nc2[25:20]   s7 = nc2[19:14]   s8 = nc2[13:8]    s9 = nc2[7:2]
    s10 = nc2[1:0] * 16 + ng[15:12]     s11 = ng[11:6]    s12 = ng[5:0]

### 2.1 Callsign (28 bits)

`NBASE = 37*36*10*27*27*27 = 262177560`. A standard callsign is padded to six characters so its third character is a digit (a leading space
is added when only the second is a digit); characters 1..6 must be: (1) letter, digit or space; (2) letter or digit; (3) digit; (4..6) letter
or space. Character codes: `0-9` = 0..9, `A-Z` = 10..35, space = 36. Then

    n = c1; n = 36*n + c2; n = 10*n + c3; n = 27*n + (c4-10); n = 27*n + (c5-10); n = 27*n + (c6-10)

(letters and space as 10..36 give 0..26 after subtracting 10). Special words: `CQ` = NBASE+1, `QRZ` = NBASE+2, `DE` = 267796945;
`CQ nnn` (three digits) = NBASE+3+nnn. `3DA0xx` is treated as `3D0xx` and `3Xnxxx` (letter after 3X) as `Qnxxx`. 
Compound callsigns (types 2..5 of the original protocol, `src/jt65/compound.rs`):

- Types 2 (prefix) and 3 (suffix): a prefix in a table of 339 (numbers 1..339) or a suffix in `P 0..9 A` (401..412) on one of
  the two callsigns. The number `k` (plus 450 for the second callsign) replaces the grid as `((k-1)/5)*180 + 175 + (k-1)%5`,
  a value only a grid at 85 degrees north or above would give. No grid or report can be sent with it.
- Types 4 (prefix) and 5 (suffix): any other prefix of up to four or suffix of up to three characters on the callsign after
  `CQ`, `QRZ` or `DE`. The first field is the lead word's base number (prefix: 262178563, 264002072, 265825581; suffix:
  267649090, 267698375, 267747660) plus the extension in base 37 (`0-9A-Z` and space, space padded).

A compound callsign that fits neither is refused with an error; this implementation does not send it as shortened free text.

### 2.2 Grid or report (15 bits)

`NGBASE = 180*180 = 32400`. A four-character Maidenhead locator `LLnn` gives the centre of its square's subsquare `mm` as longitude west
`dlong = 180 - 20*(L1-'A') - 2*n1 - 62.5/60` and latitude `dlat = -90 + 10*(L2-'A') + n2 + 31.25/60` (degrees); `ng = ((trunc(dlong)+180)/2)*180 +
trunc(dlat+90)` with truncation toward zero. Other values:

| field | ng |
|---|---|
| blank | NGBASE+1 |
| `-01`..`-30` | NGBASE+1+n |
| `R-01`..`R-30` | NGBASE+31+n |
| `RO` | NGBASE+62 |
| `RRR` | NGBASE+63 |
| `73` | NGBASE+64 |
| other reports -50..49 | handled as grid `KAnn` (n+50), with `R` as `LAnn` |

A trailing ` OOO` on the message is not packed; it only selects the other sync phase (section 4).

### 2.3 Free text

Messages that do not pack as above are text of up to 13 characters from `0-9A-Z +-./?` (42 symbols, others become space). Characters 1-5 give
`nc1`, 6-10 give `nc2`, 11-13 give a 17-bit `nc3` (each as base 42, most significant first); then `nc1 = 2*nc1 + nc3[15]`, `nc2 = 2*nc2 +
nc3[16]`, `ng = (nc3 & 32767) + 32768`.

## 3. Reed-Solomon code

GF(64) with primitive polynomial `x^6 + x + 1` (0x43), alpha = x. The code is the (63,12) code whose generator polynomial is
`g(x) = prod_{k=3}^{53} (x - alpha^k)` (51 roots, first root alpha^3). A codeword is `c(x) = d(x) x^51 + (d(x) x^51 mod g(x))` where the
twelve message symbols `s1..s12` are the coefficients of `d(x)` with `s12` the constant term (that is, `s1` has the highest power). The
transmitted order is the coefficient order from `x^0` upward: `sent[j]` is the coefficient of `x^j`, so `sent[0..50]` are parity and
`sent[51..62] = s1..s12`.

## 4. Interleave, Gray code, tones

Interleave: view `sent` as a 7 x 9 matrix `a[i][j] = sent[i + 7j]`, `i` in 0..6, `j` in 0..8; the new sequence is `new[j + 9i] = a[i][j]`
(a transpose). Gray code each symbol: `g = n XOR (n >> 1)`.

The 126-bit sync pattern `P` (1 = sync-tone-bearing position in the normal phase):

    1,0,0,1,1,0,0,0,1,1,1,1,1,1,0,1,0,1,0,0, 0,1,0,1,1,0,0,1,0,0,0,1,1,1,0,0,1,1,1,1,
    0,1,1,0,1,1,1,1,0,0,0,1,1,0,1,0,1,0,1,1, 0,0,1,1,0,1,0,1,0,1,0,0,1,0,0,0,0,0,0,1,
    1,0,0,0,0,0,0,0,1,1,0,1,0,0,1,0,1,1,0,1, 0,1,0,1,0,0,1,1,0,0,1,0,0,1,0,0,0,0,1,1,
    1,1,1,1,1,1

Positions where `P[j] == 0` carry the 63 data symbols in order (tone = Gray symbol + 2); positions where `P[j] == 1` carry tone 0. A
message sent with the ` OOO` flag swaps the phase: data go where `P[j] == 1`, and sync where `P[j] == 0`.

Tone frequency: `f = f0 + tone * 11025/4096 * m` Hz, `m` = 1, 2, 4 for sub-modes A, B, C (tone spacing 2.6917, 5.383, 10.766 Hz).
The sync tone is tone 0 at `f0`; data tones are 2..65, so tone 1 is unused. Phase is continuous. Symbol length is 4096 samples at 11025 Hz
(4458.5 samples at 12000 Hz).

## 5. Shorthand messages

`RO`, `RRR` and `73` alone are sent as 32 repetitions of four symbols alternating tone 0 and tone `10*k` (k = 2, 3, 4). Not implemented as
a first step.

## 6. Decoding (receive)

1. Find the frame: correlate each candidate time offset and frequency against the sync pattern (sync tone on `P == 1`); the sync tone is 2 tone
   spacings below the lowest data tone.
2. For each of the 63 data symbols pick the strongest of tones 2..65 (hard) or keep the 64 energies (soft).
3. Gray decode, de-interleave (inverse of section 4), Reed-Solomon decode: errors and erasures with `2*errors + erasures <= 51`. A decoded word
   is accepted when the decoder reports success.
4. Unpack: `ng >= 32768` is free text; otherwise callsigns and grid or report are unpacked inverse to section 2.

## 7. Test oracle

`tools/jt65_oracle` (added with the encoder) builds WSJT-X's `gen65` into a command that reads message lines and prints the sent message, its type and the 126 tones.
Our encoder is compared with it for a fixed list of messages (`tests/fixtures/jt65/tones.txt`).

Reverse oracle: with `WSJTX_JT9` set to WSJT-X's `jt9` program, `tests/integration/jt_reverse_oracle.rs` checks that
it decodes audio made by our transmitter.
