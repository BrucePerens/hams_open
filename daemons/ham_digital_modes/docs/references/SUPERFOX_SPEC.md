# SuperFox (WSJT-X 2.7+): what we implement and what is open

Written 2026-12-23 from the official WSJT-X source (https://github.com/WSJTX/wsjtx, `v3.3.0-beta11`): https://github.com/WSJTX/wsjtx/tree/v3.3.0-beta11/lib/superfox
(`sfox_pack.f90`, `sfox_unpack.f90`, `sfox_mod.f90`, `sftx_sub.f90`, `sfox_gen_gfsk.f90`, `superfox_qpc_2.txt`).
Facts only, no code copied; WSJT-X is a test oracle only.

## Signal

One constant-envelope transmission of 151 symbols of 1024 samples at 12 kHz (0.0853 s, baud 11.72), 128 tones
spaced one baud apart, plus tone 0 as the sync tone. 24 of the 151 symbols are sync (tone 0), at symbol numbers
1 2 4 7 11 16 22 29 37 39 42 43 45 48 52 57 63 70 78 80 83 84 86 89 (1-based); the other 127 carry the code symbols,
each value `v` sent as tone `v + 1`. GFSK with BT 8 and modulation index 1, ramps of 1/8 symbol at both ends; WSJT-X
renders it at 48 kHz (4096 samples per symbol) on a 750 Hz base. Fox transmits on the 15 s slot like FT8.

## Message (built: `src/ftx/superfox_msg.rs`)

Payload 329 bits = 47 seven-bit symbols, then a 21-bit CRC in three more symbols (50 information symbols).
Bit numbers below are 0-based, most significant bit first.

| bits | content |
|---|---|
| 326..328 | type `i3`: 0 standard, 2 hounds with free text, 3 CQ (1, compound Fox call, is never sent and not decoded) |
| 306..325 | 20-bit field (the sender's 6-digit one-time number; carried, not interpreted by us) |
| 305 | MoreCQs flag |

Type 0: Fox call c28 at 0; Hound slot `k` (1..9) c28 at `28k`. Slots 1..5 are answered RR73; slots 6..9 carry the
reports at 280, 285, 290, 295 (5 bits each, report + 18, so -18..+12; 31 is RR73). Unused slots hold the c28 of
`QU1RKS` (203514677). Type 2: Fox call, hounds 1..4 at `28k`, their reports at 140 + 5(k-1) (RR73 by default),
26 characters of free text as two 71-bit FT8 free-text fields at 160 and 231, padded with `.`. Type 3: the Fox call
as eleven base-38 characters (` 0-9A-Z/`) in 58 bits at 0, the grid in 15 bits at 58 (the JT65 grid number: 2-degree
longitude steps from the square centre truncated, times 180, plus latitude steps), optional free text at 73 and 144
(all 224 bits from 73 hold QU1RKS when absent). Calls are the FT8 c28.

CRC: Jenkins lookup3 `hashlittle` with initial value 571 over the 47 payload bytes (each 0..127), low 21 bits.
Symbol order handed to the code: CRC low 7 bits, middle 7, high 7, then the 47 payload symbols last to first.

Receivers show one line per Hound (`W9XYZ KH1DX -14`, `K1ABC KH1DX RR73`), the free text, and `CQ FOXCALL` when the
MoreCQs flag is set.

## Open: the error-correcting code (not built)

The 50 information symbols are encoded with a (127,50) q-ary polar code over 128 symbols (Nico Palermo IV3NWV): a
128-point polar transform over GF(2^7) addition with 50 information positions chosen from a table, the first output
symbol punctured. The encoder structure and the decoder (belief propagation with Walsh-Hadamard convolution) are in
GPL source and can be re-described; the information-position table is in a file whose header states it may be
used only with WSJT-X and that no derived work may use it without the author's written permission. We do not use it.
Without that table a transmitter or receiver of ours cannot interoperate (question in night_shift_questions).
Everything above this layer is built and checked against WSJT-X's packer (`tools/sfox_oracle`,
`tests/integration/superfox_oracle.rs`).
