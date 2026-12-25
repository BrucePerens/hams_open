# Classic FT8 Fox (DXpedition mode) transmit (our own implementation)

Written 2026-12-22 from the official WSJT-X source (https://github.com/WSJTX/wsjtx, `v3.3.0-beta11`):
`lib/ft8/foxgen.f90`, `foxfilt.f90`, `DXpedQuickStart.txt`, and `lib/77bit/packjt77.f90` (message type 0.1).
Facts only, no code copied; WSJT-X is a test oracle only. Messages are the FT8 codec's:
`FTX_CODEC_SPEC.md` (the "CALL1 RR73; CALL2 <FOXCALL> rpt" form is type 0.1).

## Transmit

1. Up to five Fox messages per transmission ("slots"), each packed and tone-mapped as an ordinary FT8
   frame: 79 symbols of 0.16 s.
2. Audio is 48 kHz. Slot `n` (0 to 4) has its lowest tone at `nfreq + 60 n` Hz; tone `t` is
   `+ 6.25 t` Hz. Each slot is a plain continuous-phase FSK sine, `sin(phi)`, with `phi` advancing by
   `2 pi f / 48000` per sample and `f` stepping at the symbol edges (7680 samples per symbol); there is
   no Gaussian smoothing. The slots are summed.
3. Normalize the sum to peak 1.
4. Band-pass in the frequency domain (the sum zero-padded to 614 400 samples, so bins are 0.078125 Hz):
   passband from `nfreq - 3.125` Hz to `nfreq + 46.875 + 60 (slots - 1)` Hz, a raised-cosine skirt
   `(1 + cos(pi d / 50)) / 2` 50 Hz wide outside each edge (`d` the distance from the passband edge in Hz),
   zero beyond the skirts.
5. Normalize to peak 1 again. The Fox transmits on an even 15 s slot, starting 0.5 s in, like any FT8.

Hounds call anywhere in 1000 to 4000 Hz. Fox slot choice, queueing and repeat counts are operator software, not signal format.

## Hound (read from WSJT-X `HoundTransmissionPolicy.cpp` and `DecodedMessageReaction.cpp`, 2026-12-23)

(The DXpedQuickStart prose says Hounds answer 350 Hz above where the Fox called them; the code does otherwise,
and we follow the code.)

1. The Hound calls `FOX HOUND GRID` on a frequency of 1000 to 3000 Hz (WSJT-X moves a Hound whose Tx frequency
   is below 999 Hz to a random one in 1000..2999 when it starts calling).
2. A message from the Fox to the Hound with a signed report (`HOUND FOX -13`, or the second half of
   `OTHER RR73; HOUND <FOX> -13`) makes the Hound send Tx3 `FOX HOUND R-nn`, `nn` being its own measured SNR of
   the Fox, on the Fox's audio frequency (the frequency the report was decoded at; the Fox listens below 1000 Hz).
3. If a repeat of that reply is needed it goes 300 Hz up from a Fox at or below 600 Hz, else 300 Hz down.
4. `HOUND RR73; ...` (first half addressed to the Hound) or `HOUND FOX RR73` after a reply completes the QSO:
   log it and stop transmitting. Messages from other stations or about other Hounds are ignored.

## Our code

`src/ftx/hound.rs`: `Hound` (`on_decode`, `tx_frequency`, `call_text`).

`src/ftx/fox.rs`: `waveform(texts, nfreq)`. The test round-trips three slots through our own FT8 receiver at
48 kHz. SuperFox (WSJT-X 2.7+) is the separate next step.

Oracle check (2026-12-23): `tools/fox_oracle` builds WSJT-X's own `foxgen_for_state`/`foxfilt`; `tests/integration/fox_oracle.rs`
shows our waveform within 1e-3 of it per sample for 1 to 5 slots.
