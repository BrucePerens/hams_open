<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
# Mercury-compatible HF data modem (`ham_digital_modes::mercury`)

A modem and link protocol that interoperates with Mercury (Rhizomatica's HF data modem, GPL-3.0, the VARA-compatible
software TNC used for Winlink over HF). An operator gets the same on-air behaviour as Mercury from software that is
library code: samples in, samples out, bytes in, bytes out.

## What it does

* Floor mode (`mfsk`): the 500 Hz and 2 kHz MFSK frame with its LDPC (rate 8/16) code, interleaver, CRC-16, the
  arithmetic-coded callsigns of the CALL and ACCEPT frames (`connect`) and the ACK, BREAK, HAIL and NAV tone
  patterns (`patterns`).
* OFDM data modes (`ofdm`): the DATAC family and Mercury's QAM variants, with their accumulator LDPC codes, golden-prime
  interleaver, clipper and band-pass transmit chain, and a receiver (preamble correlation, pilot channel estimate,
  min-sum decode).
* Carousel ARQ (`arq`): erasure-coded blocks, control and data frame layouts, the caller-as-timing-master turn rules and
  link adaptation over the seven speed levels.
* Session layer (`session`): connect, data, hang-up over the ARQ, as a state machine that owns no clock, radio or audio.
  The host feeds it frames, patterns, time and application bytes and takes actions back.

Nothing here opens an audio device, a socket, a radio or a clock, so nothing here can key a transmitter. The hams.com
relay wraps it with the VARA-compatible TCP interface, the audio path and its transmit gate. Two offline tools
(`examples/mercury_mfsk_tool.rs`, `examples/mercury_arq_tool.rs`) run it from files and a line protocol, so it can be
compared with a real Mercury binary side by side.

Tests: unit tests beside each module (`src/mercury/*_tests.rs`), and `tests/mercury_mfsk_tool.rs` for the tool. The
per-function stories are `mercury_mfsk_connect_patterns.md`, `mercury_ofdm.md`, `mercury_carousel_arq.md` and
`mercury_session.md`; structure descriptions are in the README's Mercury section.

## Provenance

The code is implemented from our own written specification of the Mercury protocol (frame layouts, tone patterns,
OFDM mode table, carousel rules, ladder, session and connect behaviour), which was written after reading Mercury's
source to document how it behaves. No Mercury code was copied, and the Rust is not a translation of it. Agreement
with Mercury is checked, not assumed: the hams.com repository holds a side-by-side harness that runs a real Mercury
beside this code on the same inputs (transmit audio within one least significant bit, decode of each other's bursts,
identical ARQ actions and deadlines at every step).

Fixed data tables (`src/mercury/data/`) are parameters of coding schemes and filters, not code. Where each came from:

| File | Content | Origin |
|---|---|---|
| `mercury_ldpc_8_16.txt` | parity-check graph of the floor mode's rate 8/16 LDPC code (800 checks) | values extracted from Mercury 1.9.26's `C_8_16` table (`modem/mfsk/mfsk_ldpc_8_16.c`, GPL-3.0) for interoperability. Factual interoperability data, not copyrightable under 17 U.S.C. 102(b); to the extent any copyright applies, licensed AGPL-3.0-or-later (file header, `LICENSING.md`) |
| `mercury_nav_tones.txt` | the twelve fixed NAV tone lists (8 tones each) | values extracted from Mercury 1.9.26's `mfsk_nav_tones` (`modem/mfsk/mfsk.c`, GPL-3.0) for interoperability. Same statement: factual data, not copyrightable under 17 U.S.C. 102(b); to the extent any copyright applies, licensed AGPL-3.0-or-later |
| `mercury_ofdm_H_*.txt`, `mercury_ofdm_HRA_56_56.txt` | the nine accumulator LDPC parity tables of the OFDM modes | values extracted mechanically from the codec2 / Mercury 1.9.26 `modem/freedv/*.h/.c` code tables (codec2 is LGPL-2.1) for interoperability; the extraction is a script, not hand copying |
| `mercury_ofdm_filters.txt` | five transmit low-pass FIR prototypes (8000 Hz) | values from codec2's `filter_coef.h` (LGPL-2.1). They are Hamming-windowed sinc filters; two (`filtP1150S1350`, `filtP1400S1600`) are reproduced by that formula to double precision, the others to within 0.05 percent of the peak tap, so the table is derivable from the formula |

No file in this module is a copy of Mercury source code; the two tables from Mercury (above) are data, with the statement given there.

Every `docs/*/MERCURY_*.md` path named in the sources, tables and stories resolves to a file (the specs are in `docs/references/`); `tests/mercury_doc_refs.rs` checks it. [@ANCHOR: mercury_doc_refs_resolve]

Each table file starts with its SPDX line: the seven OFDM tables and three filters that come from codec2 (checked entry for entry against codec2's `src/H_*.c` and `src/filter_coef.h`) are LGPL-2.1-only; the two `H_IRA_3072_*` tables are not in codec2 and are AGPL-3.0-or-later with the 17 U.S.C. 102(b) note. `tests/mercury_data_headers.rs` checks it. [@ANCHOR: mercury_data_headers]
