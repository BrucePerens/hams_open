# Mercury spec part 2: the carousel ARQ at the MFSK floor (clean-room)

Continues `MERCURY_PROTOCOL_SPEC.md` (sections 8 and 11) and `MERCURY_SPEC_PATTERNS.md`. Same basis: written from reading Mercury 1.9.26 (its carousel, erasure code and turns sources and its CAROUSEL-TURNS document) under Bruce's ruling of 2026-11-28, in our own words, no code copied. Implemented in the relay's mercury_arq module; checked step by step against Mercury's own carousel by the arq_diff harness script of the Mercury oracle tools.

Mercury 1.9.27 (connect minor 3) changes the control frame's mode, the ladder and some turn bookkeeping: `MERCURY_SPEC_LADDER.md` section 12 and `MERCURY_SPEC_PSK.md`. Nothing in this part's frame layouts, CRCs or patterns changed.

## 0. Scope

The carousel is Mercury's only data plane once a session is connected. This part specifies it for a station that transmits only MFSK (Mercury's `mfsk_tx_only`, the CALL's "transmit only MFSK" bit): every frame, control frames included, is one 98 byte MFSK frame, and the rung never leaves the floor. For such a station these parts of Mercury's carousel have no effect and are not specified: the other six rungs' modems, link adaptation (rung choice, probing, dead and gated rungs), SNR readings, control-deafness tracking, inline polls, both-ways keydowns (poll plus round), NAV headers, the callee's rung fallback. A peer that is not MFSK-only still works with us: it learns from our CALL or ACCEPT that we transmit only MFSK and keeps its rounds to us on the floor, and it puts its control on MFSK. A station that is not MFSK-only (the ladder, link adaptation and everything listed above as not specified) is in `MERCURY_SPEC_LADDER.md`. What the session FSM does around the carousel (CALL/ACCEPT retries, DISCONNECT frames, the lost-peer watchdog) is in the main spec and section 9 here.

## 1. Model

Two stations, half duplex. The caller is the timing master M, the callee is S, for the whole session whichever way data flows. Per direction the receiver drives: it says what a block still needs and how many frames it wants next (a poll); the sender answers with a round of frames. Only M keys on timers of its own, and only where S cannot be on the air; S keys only in slots anchored to the end of a keydown of M's that it decoded. So there is no carrier sense in the protocol: a keydown also waits while `keyed` (the host's "peer is on the air" sign) is set, but the safety comes from the slots.

Application data is cut into blocks. A block is up to 96 pieces of 23 bytes, erasure coded (section 3); any K distinct pieces rebuild a block. A round is one or two floor frames of up to four pieces each.

## 2. Constants

All times in ms. A = air time of one floor frame (13500 on the 1 kHz floor, 27000 on the 500 Hz one: `floor_air_ms`).

| Name | Value | Use |
|---|---|---|
| frame | 98 bytes | MFSK payload; control frames fill it too |
| piece | 23 | session started on the floor (24 elsewhere, see section 8) |
| K max | 96 | data pieces per block |
| window | 8 | open blocks; ids travel mod 16 |
| frame header / segment header | 2 / 4 | |
| block check | 4 | CRC-32 bytes ending every block |
| pieces per frame | (98-2-4)/23 = 4 | |
| head, tail | 110, 200 | lead before and after a keydown's frames |
| burst gap | 200 | silence between frames of a round (floor) |
| pattern air | 640 | an ACK or BREAK burst |
| guard G | 700 | M's guard either side of a slot; listen-before-talk hold |
| response guard Tg | 900 | S's slot opens this long after the end of the keydown it answers |
| lead max | 410 | longest head plus transmit delay |
| D (MFSK) | 4500 | latest an MFSK frame decodes after its end and still anchors an answer |
| D (pattern) | 800 | latest a pattern is detected after its end |
| control frame air | A (floor) | S's control answer, 3740 if it were on the control mode |
| keydown cap | max(1, min(15, 30000/A)) frames: 2 at 13500, 1 at 27000 | per keydown; a station may cap lower (`max_keydown_ms`, then also head and tail must fit) |
| turn quantum / cap | 30000 (or two full rounds, if more) / +15000 | when a driver with data of its own hands over |
| continuation slots K_floor | 2 | a floor poll asking for more than one frame |
| floor silent max | 6 | rounds in a row the sender continues with no answer |
| floor poll every | 4 | patterns in a row before a real poll |
| window-full / stuck | 6 ids / 2 rounds | when the receiver stops answering with patterns |
| idle poll | 3000 first, doubled to 60000 | M's ask when nothing is in flight |
| app grace | 1000 | how long an ack waits for the application's reply |
| carrier check | 250 | re-check of a held keydown |
| watch | 1000 | M's sampling of the air in S's answer slot |
| block air | 60000 | a block is cut to about this much airtime, 8 to 96 pieces: 20 pieces at A = 13500 |
| rung memory decay | 0.8 | per scored round |

Rung table (air, payload bytes, burst gap), used for the frame counts of any rung named in a received poll and for the longest answer S might send (`r_cap`): 0 floor (A, 98, 200); 1 MFSK 2 kHz (6950, 98, 200); 2 DATAC4 (5800, 54, 100); 3 DATAC3 (3820, 126, 100); 4 DATAC1 (4810, 510, 100); 5 DATAC17 (5900, 1184, 100); 6 QAM16C2 (3300, 1183, 200). Keydown cap per rung is the same formula, except rung 2 is capped at 3. A poll that names rung 7, or more frames than the rung's cap, is corrupt and dropped.

## 3. The block layer

**Cutting.** The sender takes up to `K*23 - 4` application bytes (K from the table above), appends a 4 byte check, zero pads to a whole number of pieces. K = ceil((bytes + 4) / 23). The check is CRC-32 (IEEE, reflected, initial and final 0xFFFFFFFF) over: the session key as 4 bytes little endian, the block's 8 bit id, K as one byte, then the application bytes; stored little endian after them. The session key is the session's CRC seed (MERCURY_SPEC_PATTERNS.md) zero extended. Block ids count 0, 1, 2, ... and wrap at 256.

**Erasure code.** Systematic Reed-Solomon over GF(256), field polynomial x^8+x^4+x^3+x^2+1 (0x11D, generator element 2). Pieces 0..K-1 are the data pieces. Repair piece j (piece index K+j, j < 256-K) is, byte by byte, the sum over data pieces i of c(j,i) * data_i, with c(j,i) = 1 / (j XOR (256-K+i)) in the field (a Cauchy matrix, "+" is XOR). Any K distinct pieces recover the block by inverting the K by K matrix of their rows. Piece indices on the wire are 8 bit and wrap at 256, so the sender cycles: data, repair, then data again.

**Receiver.** A block opens (is `known`) on its first segment: K and the pad give the length K*23 - pad (which includes the check); a later segment of the same block that disagrees on K or length ends the session's trust (the pieces seen so far cannot be told apart from a corrupt frame's). Pieces are kept by index; once K distinct pieces are in, the block is decoded and its check verified: a failed decode or check ends the session's trust (`failed`), nothing more is delivered, and the host must end the session. Delivery is ahead of the check: the block at the window base streams to the application as far as its data pieces 0, 1, 2, ... have arrived contiguously (repair only fills gaps), so a slow direction delivers continuously; when that block is decoded its remainder is delivered, its slot clears and the window base advances by one. A segment whose block lies 8 or more behind the base (mod 16) is a round the receiver already finished: it sets `rx_break` so the next answer is a BREAK.

**Window.** At most 8 blocks are open on the sender, and a new one is opened only while the span from the oldest open block's id to the next id is under 8, because ids are 4 bits on the wire (resolved to the id nearest the receiver's base, within -8..+7).

## 4. Wire layouts

**Data frame** (98 bytes): byte 0 = frames left after this one in the keydown (4 bits) << 4 | "bytes still unopened at the sender" << 3 | slot index of S's answer (3 bits, 0 outside slots). Byte 1 = poll id of the poll this round answers (4 bits) << 4 | (next block id - 1) mod 16. Then segments until a segment with count 0, fewer than 4 bytes left, or eight segments. Each segment: 4 byte big endian header = block id mod 16 (4 bits, 31..28), K-1 (7 bits, 27..21), piece count 1..63 (6 bits, 20..15), first piece index (8 bits, 14..7), pad bytes (5 bits, 6..2), bit 1 = "this round is anchored on a pattern" (first segment only), bit 0 = "the sender is control-deaf" (first segment only; always 1 for us); then count pieces of 23 bytes. A frame is dropped whole if K > 96, pad >= 23, or the pieces overrun the frame. A frame whose "frames left" is at least the keydown cap of the rung is corrupt and dropped. Every frame has at least one segment.

**Control frame on the floor**: byte 0 = 0x07 (no data frame starts with it: its byte 0 would need slot 7), bytes 1..14 the 14 byte control message, zero fill. A frame starting 0x07 that does not decode as control is tried as data.

**Control message** (14 bytes), types POLL (0), REQ (1), STATUS (2) and POLL with "ending" (3; the sender's application has hung up):

| Byte | Bits | Field |
|---|---|---|
| 0 | 7..6 type, 5 has_data, 4..1 poll id, 0 control-deaf | |
| 1 | 7..5 level, 4..1 n (frames asked), 0 low bit of the SNR code | |
| 2 | 7..4 loss16 = round(15 * smoothed round loss), 3..0 window base mod 16 | |
| 3..9 | eight 7 bit needs, block base+0 first, high bits first | remaining pieces needed of that block, 0 = delivered, 127 = not seen |
| 10 | gap | first data piece missing in the base block, 255 none |
| 11 | 7..5 high bits of the SNR code, 4..2 h_level, 1..0 middle bits of the SNR code | |
| 12 | 7..4 h_n, 3..0 h_id | a round following in the same keydown; REQ: h_id = the keydown being asked about |
| 13 | 7..4 (next block id - 1) mod 16, 3 unopened, 2 hint speaks, 1..0 backlog class | backlog: 0 none, 1 <= 90 bytes, 2 <= 460, 3 more |

The 6 bit SNR code is 63 for "no reading", which we always send (the code's low bit is byte 1 bit 0, its bits 2..1 are byte 11 bits 1..0, its bits 5..3 are byte 11 bits 7..5). A message is dropped for level or h_level >= 7, n or h_n above the keydown cap of the rung named, a need above 96 other than 127, a gap >= 96. STATUS and REQ carry zero in the poll fields (gap 0, needs 0), not "unseen". POLL fields: base, needs and gap describe the sender's own receive window (what the poll's receiver still needs of the peer's blocks); `level` 0 and `n` the frames asked, n = 0 meaning "ack only, done". STATUS: poll id of the poll answered, hi, has_data, unopened. REQ: the round last sent (n frames, h_id its keydown id) and the same hints; M sends it when it heard no answer to a round.

**Patterns.** ACK and BREAK tone bursts (MERCURY_SPEC_PATTERNS.md) carry no id. At the floor: ACK = "keep going"; BREAK = "the block your round carried is delivered".

## 5. The sender

A station sends rounds when it is the timing master with data, or as S in a slot after a poll or a pattern. `tx_n` is the frame count last asked; `tx_poll_id` the poll id its frames answer (S) or the keydown id (M).

**Building a round** (`n` frames at the floor, answering id `p`): margin = loss*1.3 + 0.05 (loss = the receiver's last reported loss, initially 0.1). While the pieces queued (sum over open blocks of ceil(need*(1+margin))) are fewer than n*4, fewer than 8 blocks are open, application bytes remain, no open block is un-stopped (see BREAK) and the window span allows, cut a new block. If nothing is open or n < 1: nothing. A floor round carries only one block: the oldest not stopped, or, if all are stopped, the oldest again (repair). Frames needed = ceil(want/4) clamped to 1..n, want = ceil(need*(1+margin)). In frame 0 only, if the receiver named a gap (`resend` set from the last poll), first a segment of min(2, K-gap) data pieces starting there; that does not advance `next` or the counts. Then the block's pieces `next`, `next+1`, ... mod 256 are put in until `want` is met (each piece sent increments `sent` up to 256 and `round_sent`); a frame is filled to the end and once `want` is met it is topped up with more pieces of the same block (never a second segment of the same block directly after its own). Frame headers: left, unopened, slot, poll id, hi, control-deaf and pattern-anchor flags as in section 4. Gap between frames 200.

**Poll received** (`apply_need`): for each open block, off = (id - base) mod 16. If off >= 8 the block lies behind the receiver's base: delivered. Otherwise its need is the poll's value, with "not seen" (127) meaning all K. A need of 0 retires the block (its application bytes are reported as confirmed and it is dropped). Any other need is stored, the block's `stopped` flag is cleared, and `resend` is set to the poll's gap when the block is the base block and the gap is below K, else cleared. **Pattern received** while a floor round is out (`floor_waiting`): the round was answered; `tx_n` = keydown cap; BREAK additionally stops the block the last round carried (`floor_blk`) if at least K pieces of it have been sent: need = 0, no resend. BREAK never retires: only a poll does.

## 6. The receiver

State: window base `rbase`, `peer_hi` (highest block id the peer has opened, from every frame: resolved mod 16 near the base), `peer_unopened`, `loss_est` (initially 0.1), the floor rung's `sent` and `lost` frame counts (decayed by 0.8 per scored round), `poll_n` (frames asked), `round_seen`, `round_frames` (seen + left of the latest frame), `rx_tail` (the round's last frame arrived), `status_seen`, `floor_patterns`, `floor_streaming`, `stale_rounds`, `rx_break`.

**Scoring a round.** frames = round_frames (or, with the tail unheard and frames asked beyond what was seen: the frames that fit, bounded by what was asked; M bounds it by S's slot, S by the end of its own last keydown to the end M's round announced). loss = max(0, 1 - seen/frames); loss_est = (loss_est + loss)/2; sent = 0.8 sent + frames; lost = 0.8 lost + frames*loss. A poll or pattern that drew nothing at all is scored as one frame lost.

**What to ask next** (`rx_next`): if the peer's direction is done (a STATUS answered, or nothing unopened and every block opened is delivered): the final ack-only poll (n = 0). Otherwise if a floor round came since the last poll, and fewer than 4 patterns went since the last poll, and the peer's window is not full (peer_hi + 1 - polled_base >= 6 mod 256) and not stuck (the last two rounds each carried nothing new): a pattern, BREAK if `rx_break` else ACK. Else a poll for `poll_size` frames: min(keydown cap, earned, what fits the rest of the turn if M has data of its own, what is still needed when every block the peer has is known) with earned = 1 + floor(got) or 1 + floor(2 got) once the rung has sent two frames and lost under 0.05 (got = sent - lost).

**Poll content**: base = rbase; needs for the eight ids from the base: 127 unseen, 0 done, else K - have; gap = first data piece missing in the base block; loss16; has_data; hi; unopened; hint bits.

## 7. Turns: M

M keeps a log of its own keydowns, each with end time `e`, the longest answer S may send `r`, S's lateness `d`, `k` continuation slots and their period `p`, S's response guard `tg` (900), and which of its slots M has heard S use (`done` bits). S's slot i of a keydown spans [e + tg + i p, e + tg + i p + d + r]. **M may key a keydown of length L at s only if [s - G, s + L + G) misses every slot not marked done**; the earliest such s is found by pushing s past each overlapping slot until none does. The exception is a slot M has heard S's keydown in end to end. Log entries older than their last slot plus G are dropped (at most 16 are kept).

A keydown's kind and its entry:
- POLL (n frames): r = max(S's round of n frames, S's control answer) with lead and tail; d = 4500; k = 2 if n > 1 else 0, period = r_round + d + 4500 + 2G + S's longest control keydown.
- ack-only POLL (done): r = S's control answer, k = 0.
- PATTERN: r = the floor round if M heard a round since its last keydown (round_seen > 0) else the longest round of any rung (`r_cap`, 31910 at the default floor), at least a control answer; d = 800; k = 2; period from the floor round.
- ROUND (M's own data): r = max(control answer, a pattern's 1250); d = 4500; k = 0. If no data: a STATUS goes instead and the entry becomes a REQ's.
- REQ: r = control answer, d = 4500, k = 0.

Control answer = lead max + A + tail on the floor. Lengths of M's own keydowns: head + frames + gaps + tail (a poll or REQ: head + A + tail; a pattern 950). M also holds a keydown while the host reports the peer on the air (re-check every 250) and until 700 after the last frame or carrier it heard; a reservation-type sign (preamble, NAV) held for longer than any keydown plus a guard is ignored.

**Deciding** (at each timer fire, with a phase: idle, send, recv):
- *idle*: with data of its own, plan a ROUND (phase send); else if S said it has data, plan a poll as in recv; else go idle: set idle, arm the next ask after the idle backoff (none for the first ask; then 3000 doubled up to 60000 as long as S was ever heard), plan nothing. The idle ask is a one frame POLL (`idle_poll`); if S did not answer it, or answered with no round and has no data, M decides idle again and re-arms 3000 after the keydown's own slot logic (it asks again 3 s after deciding).
- *send* (after a round): if S has data and M has none or the quantum has passed: poll. If M has no data: idle. If S did not answer the round (no poll, status or pattern heard): at the floor continue with another round up to 6 times in a row (`floor_silent` counts up to 6, reset by any answer), then send a REQ (counting `reqs`); if S answered: reset and plan the next ROUND.
- *recv* (S's round or answer heard, or its slot over): score the round (or one frame lost if nothing was heard at all and no STATUS: `silent_polls` += 2 up to 4), deliver. If M has data and (S's direction is done, or the turn quantum has passed and a block completed, or 45 s passed): hand the turn over (plan a ROUND, phase send). Else ask next as in section 6; a final ack-only poll puts M idle.
- Planning a round or poll arms the timer at `now`; the keydown starts at the earliest slot-free time and after listen-before-talk. At the floor if the round does not fit before S's next slot, M tries a shorter round, else a REQ, whichever can start first.
- A keydown ending (`on_tx_done`) logs it, sets "waiting", and arms the timer at the end of S's response slot + G; M also arms a watch every 1000 through S's response slot if the keydown opened continuation slots, and frees them (marks them done) if the air stayed empty by the slot's end.

**Frames heard by M**: any data frame of S's (a round): pieces taken, round counted, and the end of S's keydown is learned (this frame's time plus `left` more frames and tail); M decides at that end. A POLL of S's: `apply_need`, S's has_data and hi, S's reported loss, `tx_n` = n asked if n > 0; "S answered"; "ending" = S's application hung up (M_END); then M decides at now + 200. A STATUS: marks status_seen if its poll id is M's current poll id, S's has_data, hi; if S has nothing M closes all continuation slots of that keydown. A REQ is ignored by M. The slot S used is closed from the frame's slot index, keydown id and "pattern anchor" flag (or, unidentified, if exactly one open slot can contain the end time). Closing a slot also closes every slot of older keydowns. A pattern heard (ACK or BREAK) is taken only if M is waiting for its floor round to be answered, and only if it could be S's answer: not before 900 + 750 after M's keydown ended (less 200), and not after the slot's end + 800.

## 8. Turns: S

S keys only in a slot. An **anchor** is set by any decoded keydown of M's (unless the frame decoded more than 4500 late): the anchor remembers the kind (poll with n frames, final ack, M's round, REQ, pattern), M's keydown id, the end of the keydown as S learned it (from the frame's own "left", the control frame's tail, or a pattern's end), the lateness allowance, continuation slots k and period p. A frame of the same keydown that gives an earlier end moves the anchor's end earlier; a new keydown replaces the anchor. Slot i opens at end + 900 + i*p.

At slot 0: poll anchor or pattern anchor: send my round (if I have data; else a STATUS for the poll; with no data at all, an ack-only poll anchor makes me idle). M's round anchor or a REQ: answer it as receiver (section 6): score (a REQ about a round S never heard scores that many frames lost), then a poll, a pattern or the final ack. Final-ack anchor: STATUS if I have data, else idle. Continuation slots 1..k: only after a round of mine on this anchor, and only while I still have data: another round. S sends nothing in a slot where its transmitter is still busy. If M's round just completed M's direction and S has nothing yet but may be answered by its application, S waits up to min(d/2, 1000) into the slot before answering. After the slot's last continuation the anchor ends.

S's patterns: a pattern is only accepted by S if it could be M's answer to S's round: S's keydown ended at least 700 + 750 - 200 earlier and the pattern arrives before S's next slot. A pattern anchors S's next round (k = 2) at the pattern's end.

S arms a fallback timer on everything it hears from M; at the floor it fires and does nothing (it only matters above the floor).

## 9. Session hooks

- **Seed and key.** The session seed of MERCURY_SPEC_PATTERNS.md has, as its piece size byte, 23 when the session's start rung is 0 (the caller reads it from the ACCEPT, the callee wrote it) and 24 otherwise. The key of every block's check is the seed. Every frame's CRC is XORed with the seed from the moment the ACCEPT is sent (callee) or heard (caller).
- **Ending.** The application hanging up: the callee's polls carry "ending" (type 3) once it holds all of M's data; M, holding all of S's data as that poll says it, reports the end (`on_frame` returns true) and the session sends its own DISCONNECT. M hanging up: its next ack-only poll says "ending" (`m_end`), opens no slot, and its DISCONNECT follows at once. The callee never keys a DISCONNECT on a timer: a request makes its next slot call `End`.
- **Drain budget** before a forced disconnect: 3 * (a full floor round of S + control answer + 2 Tg + 4500 + 2G).
- **Lost peer** (session FSM, not the carousel): nothing decoded from a peer for 240 s ends the session locally, idle or not.
- **DISCONNECT of M's own**: logged as a REQ-like keydown with its own `tg`, so M keeps clear of the callee's reply.

## 10. Test method

The arq_oracle.c driver in the oracle tools is a driver around Mercury's own carousel source (compiled from its tree with an include path, never copied or linked into our binaries). The mercury-arq-tool binary is the same line protocol around our core. The arq_diff script runs a scripted session (traffic, loss, outages, carrier sense, hang-ups, 13 named and any number of random scenarios) over a simulated half duplex channel with fake audio timing, once for each pairing of the two ends (Mercury both ends, ours both ends, mixed both ways), and compares every action, deadline and state line. The older diff script, given the carousel tool and its session option, also runs one live session between a real Mercury (FIFO audio, real time) and our core with real MFSK frames, to check the seed on the air. Results are in the PR descriptions.
