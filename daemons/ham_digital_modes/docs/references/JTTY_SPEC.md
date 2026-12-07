# JTTY protocol specification (for our own implementation)

Status: written 2026-12-05 from the primary sources. This is a clean-room description: it states
facts about the protocol (numbers, tables, bit layouts, algorithms). No WSJT-X code is copied;
WSJT-X is GPL-3.0 and is used only as a test oracle (see `tools/jtty_oracle/`).

Primary sources (official repository https://github.com/WSJTX/wsjtx, read at tag `v3.3.0-beta11`;
the wire format is identical at `v3.2.0-rc1`, where the mode was introduced on 2026-09-23):

- `Release_Notes.txt` (3.2.0-rc1 entry)
- `doc/user_guide/en/jtty.adoc`, `doc/user_guide/en/protocols.adoc`
- `lib/jtty/jtty_source_encoding.txt` (the canonical source grammar), and the design note jtty_design.md in the same directory
- `lib/jtty/genjtty.f90`, `lib/jtty/tbcc.f90`, `lib/jtty/jtty_fec_mod.f90`,
  `lib/jtty/jtty_tbcc_code_profile.f90`, `lib/jtty/gen_jttywave.f90`, `lib/ft8/gen_ft8wave.f90`
- `lib/77bit/packjt77.f90`, `lib/77bit/packjt77_grammar.f90` (call28 packing, ARRL section list)
- `models/FrequencyList.cpp` (dial frequencies)

## 1. What JTTY is

An untimed keyboard-to-keyboard mode for RTTY-style contest exchanges and rag chewing. A
transmission starts whenever the operator keys up and consists of one or more back-to-back frames.
Nothing is sent in receive. When PTT is on and nothing is left to send, "diddle" frames fill the gap
(a receiver ignores them; our first implementation does not generate them).

Dial frequencies (USB, audio around 1500 Hz): 1.839, 3.572, 7.078, 10.140, 14.090, 18.104, 21.090,
24.920, 28.090, 50.160 and 144.160 MHz (the RTTY-conventional frequency, or JT9's, plus 10 kHz where
needed).

## 2. Frame and waveform

- One frame = 59 channel symbols = 13 synchronisation symbols followed by 46 data symbols.
- 4 tones, tone spacing = baud rate = 12000/384 = 31.25 Hz, symbol time 384/12000 = 32 ms,
  frame time 59 x 32 ms = 1.888 s. Tone k is at `f0 + 31.25 k` Hz (f0 is the frequency of tone 0).
- Modulation is Gaussian-filtered continuous-phase FSK, modulation index 1, bandwidth-time product
  BT = 2.0: the same waveform generator as FT8 (`docs/references/FT8_FT4_GFSK_WAVEFORM_SPEC.md`)
  with 384 samples per symbol at 12 kHz instead of 1920. Half-power bandwidth 125 Hz; 99 % power
  bandwidth 127 Hz.
- Sync pattern (tone numbers, sent at the start of every frame): `0 2 2 3 0 0 3 2 1 3 1 2 0`.
- A message of N frames is the concatenation of the N 59-symbol frames, continuously modulated
  (phase continuous across frames, one GFSK stream; the FT8 ramp applies once at the start and end
  of the whole transmission).
- Receivers must handle any start time and a frequency offset: there are no T/R slots.

## 3. Channel coding

Each frame carries 34 source bits `b1..b34` (MSB first as written in section 4).

1. CRC-12 over the 34 bits, bit by bit MSB first: register r (12 bits) starts at 0; for each source
   bit `b`: `r ^= b << 11`; if bit 11 of r is set `r = (r << 1) ^ 0x80F` else `r <<= 1`; mask to 12
   bits. The 12 CRC bits are the final r, MSB first, appended to the source bits: 46 information bits
   `u1..u46`.
2. Tail-biting rate-1/2 convolutional code, constraint length K = 10 (9 memory bits), generators
   (octal) `g0 = 1167`, `g1 = 1545`.
   - The 9-bit state is the previous 9 input bits, newest in the least significant bit.
   - Tail-biting: the initial state is loaded with the last 9 information bits `u38..u46`
     (`u38` = oldest = most significant bit).
   - For each `t = 1..46`: `reg = (state << 1 | u_t) & 0x3FF` (10 bits), `c0 = parity(reg & g0)`,
     `c1 = parity(reg & g1)`, `state = reg & 0x1FF`.
3. Each coded pair maps to one tone (Gray): `(c0,c1)`: `00 -> 0`, `01 -> 1`, `11 -> 2`, `10 -> 3`.
   The 46 tones follow the 13 sync tones in the frame.

Check value used by our tests: the frame for source word `CQ K1ABC CQ` (EOM set) is verified against
the oracle (`tools/jtty_oracle`) tone-for-tone.

## 4. Source word (34 bits)

Bits are numbered 1..34, left to right, MSB first. Bits 1-32 hold the grammar word, bit 33 is
reserved and must be 0, bit 34 is the end-of-message (EOM) flag: 1 only on the last frame of a
message. The all-zero grammar word is invalid. After FEC and CRC pass, a receiver also rejects a
frame whose reserved bits are non-zero, which uses an unassigned type, family, subtype, enum or
out-of-range field, or whose bit 33 is 1; such a frame is not displayed, does not end a message
and is not used for signal subtraction.

Bits 31-32 (`i2`) select the top-level kind (bits 29-30 are `n2` for i2 = 0 or 1):

| i2 | n2 | Meaning | Rendering |
|---|---|---|---|
| 0 | 0 | CQ call | `CQ <call> CQ` |
| 0 | 1 | CALL | `<call>` |
| 0 | 2 | TU CQ | `TU <call> CQ` |
| 0 | 3 | CALL TU | `<call> TU` |
| 1 | 0 | CALL AGN | `<call> AGN?` |
| 1 | 1 | TU NOW CALL | `TU NOW <call>` |
| 1 | 2, 3 | reserved | invalid |
| 2 | - | STRUCT30 | see section 6 |
| 3 | - | TEXT5 | five 6-bit characters |

### 4.1 Call atoms (i2 = 0, 1)

Bits 1-28 are the FT8/FT4 `call28` value of a standard callsign, packed as
`n28 = NTOKENS + MAX22 + (((((i1*36 + i2)*10 + i3)*27 + i4)*27 + i5)*27 + i6)` with
`NTOKENS = 2063592`, `MAX22 = 4194304`. The six-character call field is the call right-padded with
spaces to 6 characters, but if the call's only digit within positions 2..3 is at position 2 (e.g.
`K1ABC`) it is first shifted right by one with a leading space. Alphabets: `i1` index in
` 0-9A-Z` (37), `i2` in `0-9A-Z` (36), `i3` digit (10), `i4..i6` in ` A-Z` (27).
A call is valid for JTTY only if it is 3-6 characters of `A-Z0-9`, has its last digit at position 2 or 3
(counting from 1, searching from the end of the call but never position 1), has at least one letter before that digit, has only
letters after it, does not start with `Q`, contains no `/`, and round-trips through pack and unpack
unchanged. Calls with suffixes (`/P`, `PJ4/...`) are therefore sent as text (TEXT5).

### 4.2 TEXT5 (i2 = 3)

Bits 1-30 hold five 6-bit characters, first character in the most significant position. Alphabet
(index 0-63):

    0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?!"#$%,&*()_'=[]{}<>|:;

The final TEXT5 atom is padded on the right with spaces; the padding is not part of the message.
TEXT5 characters are appended verbatim; every other atom contributes its rendering plus one space.

## 5. Message assembly and display

A message is a sequence of atoms; the last has EOM = 1. The receiver concatenates renderings (each
structured atom followed by one space; TEXT5 verbatim), strips the trailing space or padding, and
truncates the display to 80 characters. EOM is a sender-intended boundary only. A sender sends at
most 16 frames per message.

## 6. STRUCT30 (i2 = 2)

Bits 1-27 are `body27`, bits 28-30 are `family3`, bits 31-32 are `10`. Fields are listed in bit
order from bit 1.

| family | name | body27 fields | status |
|---|---|---|---|
| 000 | EXCH_NUM | role1 kind4 value17 zero5 | assigned |
| 001 | EXCH_LOC | role1 kind4 length1 token16 zero5 | assigned |
| 010 | EXCH_PAIR | schema3 pair_data23 zero1 | assigned |
| 011 | EXCH_NUM_TIME | role1 serial14 minute11 zero1 | assigned |
| 100 | MISC | subtype4 subtype_data23 | assigned |
| 101, 110, 111 | reserved / invalid | | invalid in version 1 |

`role1`: 0 = field only; 1 = full exchange, rendered with the prefix `599 `. Every `zero` field must
be 0.

Base-36 tokens: digits 0-9 then A-Z, accumulated left to right (`ABC = (10*36 + 11)*36 + 12`).
`length1` = 0 means exactly 2 characters (token < 36^2); 1 means exactly 3 characters
(36^2 <= token < 36^3).

EXCH_NUM kinds (value ranges; rendering as decimal):

| kind | name | range | rendering |
|---|---|---|---|
| 0 | SERIAL | 0-131071 | >= 3 digits (zero-padded) |
| 1 | CQ_ZONE | 1-40 | >= 2 digits |
| 2 | ITU_ZONE | 1-90 | >= 2 digits |
| 3 | AGE | 0-131071 | plain |
| 4 | POWER | 0-131071 | plain |
| 5 | CHECK | 0-131071 | >= 2 digits |
| 6 | FIRST_LICENSE_YEAR | 0-9999 | exactly 4 digits |
| 7 | GENERIC_NUMERIC | 0-131071 | plain |
| 8-15 | reserved | | invalid |

EXCH_LOC kinds: 0 STATE_PROVINCE, 1 ARRL_RAC_SECTION, 2 COUNTRY_PREFIX, 3 GENERIC_QTH,
4 LOCAL_ADMINISTRATIVE_CODE; 5-15 invalid. Rendering is the token (with `599 ` when role = 1).

EXCH_PAIR schemas: 0 ZONE_LOC3 = `cq_zone6 length1 token16` (zone 1-40) rendering `599 <zone, >=2
digits> <token>`; 1 CLASS_SECTION = `count6 class3 section7 zero7`, count 1-32, class 0-5 (= A-F),
section 1-86 indexing the ARRL section list below (index 1 = AB); rendering `<count><class>
<section>`; schemas 2-7 invalid.

ARRL section list (index 1..86): AB AK AL AR AZ BC CO CT DE EB EMA ENY EPA EWA GA GH IA ID IL IN KS
KY LA LAX NS MB MDC ME MI MN MO MS MT NC ND NE NFL NH NL NLI NM NNJ NNY TER NTX NV OH OK ONE ONN ONS
OR ORG PAC PR QC RI SB SC SCV SD SDG SF SFL SJV SK SNJ STX SV TN UT VA VI VT WCF WI WMA WNY WPA WTX
WV WWA WY DX PE NB.

EXCH_NUM_TIME: `role1 serial14 minute11 zero1`; serial 0-16383 (>= 3 digits), minute 0-1439
(rendered `HHMM`), values 1440-2047 invalid; role 1 renders `599 <serial> <HHMM>`.

MISC subtypes: 0 CONTROL = `phrase7 zero16`; 1 GRID4 = `role1 grid4_code15 zero7`; 2-15 invalid.
CONTROL phrases (id: text): 0 AGN?, 1 CALL?, 2 AGN CALL, 3 NR?, 4 AGN NR, 5 EXCH?, 6 STATE?, 7 SECTION?,
8 ZONE?, 9 GRID?, 10 RPRT?, 11 QSL TU, 12 TU, 13 QRZ?, 14 QSO B4, 15 WAIT, 16 NIL?, 17 OK?; 18-127
invalid. GRID4 code = `((f1*18 + f2)*10 + d1)*10 + d2` for locator `AA00..RR99` (A = 0), valid
0-32399; role 1 renders `599 <grid>`.

## 7. Automatic text packing (keyboard text to atoms)

Input is normalised: upper-cased, leading/trailing/repeated spaces removed, unsupported characters
(not in the TEXT5 alphabet) replaced by `#`, truncated to 80 characters first. Packing then chooses
the minimum number of frames (dynamic programme over character offsets) using these candidates at
whole-token boundaries: the six call forms (exact standard call), registered CONTROL phrases (also
inside longer text), canonical unsigned decimal 0-131071 as GENERIC_NUMERIC (field-only, or after
`599 `; no leading zeros except `0`), `599 ` + a 2- or 3-character base-36 token containing a letter
as full-role GENERIC_QTH, valid GRID4 (field-only or after `599 `), canonical CLASS_SECTION, and
TEXT5 chunks of exactly 5 characters (only the last may be padded). A structured candidate consumes
its rendering plus one following space when more text follows. Ties: prefer a structured atom, then
the longest consumed span, then ascending kind/subtype/role. The result is at most 16 frames.
The RTTY Roundup / Field Day profiles (SERIAL, STATE_PROVINCE normalisation) are out of scope for the
first implementation; the "unknown" profile is used.

Frame-count examples (unknown profile): `CQ K1ABC CQ` 1, `K1ABC` 1, `599 123` 1, `599 MA` 1,
`599 FN42` 1, `1D EMA` 1, `599 001` 2, `599 BRUCE` 2.

## 8. Golden source vectors (34 bits, hex of the 34-bit integer)

| Meaning | Hex |
|---|---|
| CQ K1ABC CQ, EOM | 0x026F78D41 |
| EXCH_NUM full SERIAL 123, EOM | 0x20007B009 |
| EXCH_LOC full STATE CA, EOM | 0x2001BA019 |
| ZONE_LOC3 05 NWT, EOM | 0x00B790D29 |
| CLASS_SECTION 1D EMA, EOM | 0x082C58029 |
| EXCH_NUM_TIME full 156 1749, EOM | 0x204E42D39 |
| CONTROL AGN?, EOM | 0x000000049 |
| GRID4 field-only FN42, EOM | 0x04A198049 |
| TEXT5 HELLO, EOM | 0x11395558D |

## 9. Receive notes (our design, not normative)

Find frames by correlating the 13-symbol sync pattern over time (any offset) and frequency; take
per-symbol energies of the four tones; run a tail-biting soft-decision decode of the 46 symbols
(wrap-around Viterbi, a few iterations); accept only if the CRC-12 is zero and the source word is
valid. Consecutive frames of one transmission follow at exactly 1.888 s. The oracle decoder
(`rjtty`) is run only in tests.
