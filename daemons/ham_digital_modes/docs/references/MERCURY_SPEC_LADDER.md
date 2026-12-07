# Mercury spec part 3: the speed ladder and link adaptation (clean-room)

Continues `MERCURY_SPEC_CAROUSEL.md` (the carousel at the floor, for a station that transmits only MFSK) and `MERCURY_SPEC_OFDM.md` (the modes). Same basis: written from reading Mercury 1.9.26, updated for 1.9.27 (section 12; its carousel, session state machine, mode table and modem glue) under Bruce's ruling of 2026-11-28, in our own words, no code copied. Private; the relay and console release hold applies.

This part covers a station that is **not** MFSK-only: it climbs the ladder of seven speed levels, puts its control frames on the control mode, measures every rung and the SNR, and falls back. Everything in `MERCURY_SPEC_CAROUSEL.md` still holds unless this part says otherwise; section numbers there are written C1..C10 here. An MFSK-only station is the special case "I transmit only MFSK" of section 4 below (its peer's deafness to it is `MFSK_TX` for good), so one implementation can do both.

## 1. Levels, ladders and rung geometry

The wire names a **level** 0..6 (3 bits; 7 is corrupt). Each end maps it to a mode through its session's ladder, fixed once the ACCEPT is through (both ends then hold the same bandwidth):

| Level | BW2300 (default) | BW500 | BW2750 |
|---|---|---|---|
| 0 | MFSK (1 kHz floor) | MFSK 500 Hz | MFSK |
| 1 | MFSK_W2 (2 kHz MFSK) | DATAC15 | MFSK_W2 |
| 2 | PSK3 (1.9.27; DATAC4 before) | DATAC4 | PSK3 (1.9.27; DATAC4 before) |
| 3 | DATAC3 | DATAC3 | DATAC3 |
| 4 | DATAC1 | DATAN1 | DATAC1 |
| 5 | DATAC17 | QAM16N1 | DATAC17W |
| 6 | QAM16C2 | QAM16N2 | QAM16C2W |

"Deep" variants: a BW2300 or BW2750 session that connected on the 500 Hz MFSK keeps that as level 0 and the rest of its ladder unchanged (level 2 is PSK3 there too). The top level allowed is the level of the bandwidth's top mode (6 on all three ladders); an unknown bandwidth gets 6. A received frame's level is found from its mode: either MFSK floor is level 0; any other mode is the level it has on whichever ladder carries it; a mode on no ladder (the 16-tone measurement MFSK) is no level and its frame is dropped.

Mode table (air time of one frame in ms, rounded; payload bytes the carousel fills, i.e. the modem frame less its 2 byte CRC):

| Mode | air | payload | Mode | air | payload |
|---|---|---|---|---|---|
| DATAC16 (control) | 3740 | 14 | DATAC17W | 4950 | 1170 |
| DATAC15 | 4400 | 30 | QAM16C2W | 2850 | 1169 |
| DATAC4 | 5800 | 54 | DATAN1 | 4600 | 243 |
| DATAC3 | 3820 | 126 | QAM16N1 | 2700 | 179 |
| DATAC1 | 4810 | 510 | QAM16N2 | 2700 | 242 |
| DATAC17 | 5900 | 1184 | MFSK | 13500 | 98 |
| QAM16C2 | 3300 | 1183 | MFSK 500 Hz | 27000 | 98 |
| | | | MFSK_W2 | 6950 | 98 |
| | | | PSK3 (1.9.27) | 4300 | 133 |
| | | | PSKC (1.9.27, control) | 1860 | 14 |

A mode missing from the table counts as 4400 ms and 14 bytes.

- **Piece size P** = 23 when the session's start level for the caller's rounds is 0 (C9), else 24. Every row, every block and every frame of the session uses it.
- **Pieces per frame** at level lv = floor((payload - 2 - 4) / P). BW2300 with P = 24: 3, 3, 5, 5, 21, 49, 49; with P = 23: 4, 4, 5, 5, 21, 51, 51 (level 2 is PSK3's 133 bytes; DATAC4's 54 gave 2 on both).
- **Gap between frames of a round**: 200 on QAM16C2 (only the 2300 Hz one) and on any MFSK, 100 on the others.
- **Round air** of n frames = n * air + (n - 1) * gap.
- **Keydown cap** of a level for a limit L (30000, or the station's own shorter limit): floor(L / air), but at most 3 on DATAC15 and DATAC4 (not on PSK3), then clamped to 1..15. With the station's own limit below 30000, n is lowered further until round air + 110 + 200 fits L. The station's own cap governs what it asks for and sends; a peer's rounds and polls are bounded by the 30000 cap (`peer cap`). BW2300 at 30000: 2, 4, 6, 7, 6, 5, 9 (3 at level 2 before PSK3).
- **Decode lateness D** of a mode: 4500 for MFSK, 1000 for OFDM (the control mode is OFDM) and for PSK.
- **Control frame**: on the control mode DATAC16, the 14 byte message alone (no marker); on the floor (section 4) as C4.

## 2. SNR

**Codes.** A control message carries how its sender hears the receiver, as a 6 bit code: round(dB) + 24 clamped to 0..62, 63 = no reading. Its bits are spread as in C4 (bit 0 in byte 1 bit 0; bits 2..1 in byte 11 bits 1..0; bits 5..3 in byte 11 bits 7..5). A decoded code c means c - 24 dB.

**Thresholds** (dB, "needs"): MFSK floor none (taken as -99), MFSK_W2 -6.5, PSK3 -3, DATAC15 -7, DATAC4 -6 (BW500 only now), DATAC3 -1, DATAN1 0, DATAC1 3, DATAC17 5.5, QAM16N1 6, DATAC17W 6.5, QAM16N2 7.5, QAM16C2 11.5, QAM16C2W 13.5. Gate margin G_snr = 3. Hysteresis H = 5.

**Start level** for a reading s: the first of these that holds, else 0: s >= 16.5 -> the level of QAM16C2 (6); s >= 10.5 -> DATAC17's (5); s >= 8 -> DATAC1's (4); s >= 1 -> DATAC3's (3); s >= -3 -> DATAC15's (1; DATAC15 sits at level 1 of the BW500 ladder, so on BW2300 this is MFSK_W2). Each is the mode's threshold plus H (DATAC3: threshold + 2; DATAC15 a fixed -3). Capped at the session's top level.

**My reading of the peer.** Every decoded frame comes with an SNR estimate; 0.0 exactly means "no estimate" and is ignored. State: `ema`, `last`, `snr_ms` (time of `last`), `valid`. On a reading r at time t (the frame's end):
1. Candidate e = 0.7 ema + 0.3 r (or r when not valid).
2. The reading is *control-only* (does not move ema) if it came on the control mode, ema is valid and a data frame of the peer was heard less than 120000 ago.
3. But if ema is valid and t >= heard + S_FALLBACK (90000; heard = the last time anything of the peer was heard): not control-only, and e = min(e, r).
4. Unless control-only: ema = e; then, if valid, with lo/hi the smaller/larger of `last` and r: lo > ema + 3 sets ema = lo, else hi < ema - 3 sets ema = hi (two readings in a row beyond the gate move it). Then last = r, snr_ms = t, valid. e is now ema.
5. The deafness update of section 4 uses e.

**Data snap.** When a data frame of the peer is heard at t and the previous one was none or 120000 or more ago, and `valid`, and this frame's reading is the one just taken (snr_ms = t), and last > ema + 1.5: the peer-report anchor (below) moves up by last - ema, and ema = last. The data-frame time is then t.

**The peer's reading of me.** A control message with a code sets `peer_db`, `peer_ms` = now, `peer_mine` = my ema at that moment (none if not valid) and `peer_level` = the start level of peer_db, forced to 0 while I transmit only MFSK, capped at the top. A message without a code keeps what was there. **How the peer hears me now** = peer_db + (ema - peer_mine), only if peer_ms is set, all three are known and my snr_ms is later than peer_ms; else unknown.

**Seeding at connect.** Both ends' carousels start with my reading of the CALL or ACCEPT I decoded (a reading of 0 or none seeds nothing): ema = last = it, snr_ms = 0, valid. The caller also takes the SNR the ACCEPT says the callee read the CALL at as peer_db with peer_ms = 1 and peer_mine = my reading. If my deafness is SNR (section 4) but the seeded reading is at least -6, it becomes HARD.

## 3. Rung statistics

Per level: `sent`, `lost` (decayed frame counts), `dead_run`, `p_ok`, `probe_fails`, `rounds`, `round_at`, `probe_at`, `backoff`. Session counter `polls` (counts scored rounds).

**Scoring** a round on lv as f frames with loss x (C6's formula gives f and x): sent = 0.8 sent + f; lost = 0.8 lost + f x. If x >= 1, dead_run += f; else dead_run = 0 and p_ok = 1 - lost/sent. probe_fails: +1 if x >= 0.5, else 0. rounds += 1; polls += 1 and round_at = polls; probe_at = now. backoff: x >= 0.9 -> 60000 if it was 0, else doubled up to 480000; otherwise 0. The receiver's loss estimate moves as C6 (halfway to x).

Definitions (lv a level; G_snr = 3):
- **marginal**: my ema is valid and below need(lv) + 3.
- **delivery**: marginal: (sent - lost) / (sent + 1); else 1 - (lost + 0.5) / (sent + 2).
- **dark**: `silent_polls` >= 4 (two dark rounds; section 7).
- **dead**: dark: dead_run >= 2. Otherwise the run needed is 2 if marginal else 4, raised, when p_ok > 0, to ceil(ln 0.02 / ln(1 - min(p_ok, 0.95))); dead when dead_run reaches it.
- **gated**: ema valid, below need(lv) - 3, and not (sent >= 3 and delivery >= 0.7).
- **allowed**: not dead, not gated; and if any lower level is dead, only when sent - lost >= 0.5.
- **reprobe due**: not gated, and now - probe_at >= backoff (60000 when backoff is 0).
- **rate**: pieces per frame * P / air (bytes per ms).
- **overhead** of a round: at level 0 with patterns available, 2550 (pattern 640 + 700 + 900 + 110 + 200); otherwise 6310 (4400 + 700 + 900 + 110 + 200), or 6310 - 4400 + floor air while my control goes on the floor.
- **air fraction** of f frames: round air / (round air + overhead).
- **earned** round: got = sent - lost; proven = sent >= 2 and lost < 0.05. If not marginal, ema valid, got >= 0.5 and lost < 0.05: the keydown cap. Otherwise 1 + floor(got) when (marginal or no valid ema) and not proven, else 1 + floor(2 got).
- **goodput**: rate * delivery * air fraction(min(earned, cap)).
- **potential**: rate * air fraction(cap).
- **probe every**: 8 if not marginal or delivery >= 0.5; else 8 << min(probe_fails, 3).

## 4. Control deafness

Each end keeps `deaf` (how I hear the peer's control) and `peer_deaf` (how the peer hears mine): 0 = hears the control mode, SNR = below it by reading, HARD = only MFSK got through at connect, MFSK_TX = the other end transmits only MFSK (for good), LOSS = control answers are being lost. Hysteresis: deaf by reading below -7.5 (DATAC15's threshold - 0.5), hearing again at -6 or more.

- **My control goes on the floor** (`ctl_on_floor`) when patterns are available and peer_deaf is set and: peer_deaf is MFSK_TX; or the peer's last report peer_db is not below -6 (it went deaf on silence: trust the flag); or "how the peer hears me now" is unknown or below -6. Otherwise on DATAC16.
- **The peer's control comes on the floor** (`peer_ctl_on_floor`) when patterns are available and my deaf is set. My frames say so: the control-deaf bit (C4: control byte 0 bit 0, first segment header bit 0) is 1 while deaf is set.
- **On every decoded frame of the peer** (data or control) its control-deaf bit updates peer_deaf, unless peer_deaf is MFSK_TX: a change of "set or not" sets peer_deaf to SNR or 0; when the peer says it hears me again and my deaf is HARD, deaf becomes SNR if ema < -6 else 0.
- **On every reading** (section 2, with e): if deaf is LOSS, e >= -3 clears it. Otherwise, unless deaf is MFSK_TX, or deaf is HARD and the frame is MFSK: compare d against the hysteresis, d = r when I was not deaf and the frame is MFSK and r < e, else e; deaf becomes SNR or 0.
- **Silence.** At the end of each keydown of mine, if patterns are available and now >= heard + T (T = 150000; 90000 for M after two REQs in a row) and not both deaf and peer_deaf are set: deaf and peer_deaf become SNR (each unless MFSK_TX), and my rounds drop to level 0 with one frame.
- **Lost asks** (M): when about to send its second (or later) REQ in a row, M not deaf, patterns available, the peer heard within 150000, ema valid and below -3: deaf = LOSS for 60000 (timer F).
- **Lost floor rounds** (M): after its second silent floor round in a row, same conditions without the SNR test: deaf = LOSS for 60000.
- **LOSS expiry** (timer F on M): deaf = SNR if ema valid and below -6, else 0.
- **At connect**: deaf and peer_deaf from the session (section 9).

A control frame on the floor (C4: marker 0x07, message, zero fill) is sent whenever `ctl_on_floor`; control frames are otherwise one DATAC16 frame. A receiver tries DATAC16 frames as control only; an MFSK frame with the marker as control first, then as data.

## 5. Choosing the level (the receiver's job)

`choose_level(now)`:
1. Among levels 0..top that have been scored (rounds > 0) and are allowed, take the best goodput (first on ties).
2. **Nothing scored and allowed**: top = the session's SNR start level (`snr_level`, section 9), or, once any round was scored, `fall(snr_level)`: the start level of min(last, ema) if valid, capped at snr_level. Then, if ema valid and my control is not on the floor: u = start level of min(last, ema); if u > top, u is unscored and allowed, top = u. If top is unscored, choose it. Else the highest unscored level below top, down to 1; else 0.
3. **Best goodput is zero**: from fall(best - 1) downwards, the first unscored level.
4. If best's delivery < 0.5 or its sent - lost < 0.5: choose best.
5. **Confirm a probe**: the first level above best that was scored in the last scored round (round_at = polls), has sent < 3 and lost < 0.05, is allowed, has potential > best's goodput, and is not below need - 1.5 by ema: choose it.
6. **SNR jump**: if ema valid and my control is not on the floor: u = start level of ema (capped); if u > best, potential(u) > best's goodput, and either (allowed and (unscored or polls - round_at >= probe every)) or (not allowed and reprobe due): choose u.
7. **Probe upward**: for each level above best: skip it if its potential is not above best's goodput; stop if it is unscored and ema is valid and below need - 1.5; if not allowed: stop unless reprobe due; if allowed, scored and polls - round_at < probe every: stop. Otherwise choose it.
8. Choose best.

**Deaf rung**: while I am deaf and patterns are available, a level asked of the peer is 0, except that with deaf HARD or LOSS a level above 0 whose earned round is at most one frame (a probe) is kept.

**Short rung for a small backlog** (both ends speak the backlog hint, C4 byte 13): given the level lv, an expected byte count b and a frame count n: nothing when lv <= 1 or b = 0. margin = 0 if b <= 90 and delivery(lv) < 0.6, else loss_est*1.3 + 0.05. pieces = ceil((b + 4) / P * (1 + margin)). Over levels lv down to 1 (skipping levels other than lv that are not allowed, and any whose frames needed exceed its cap), take the one with the shortest round air for those pieces (first found wins ties, so lv itself on a tie). If that is another level, or the frames needed on lv are fewer than n: n = those frames. Expected bytes: on S, what M still needs to send when every block is known and nothing unopened (pieces still missing * P), else the peer's backlog as hinted (90 small, 460 medium, 0 for none, large or unknown). On M, the hinted backlog, and when the hint says none: the length of the peer's last message (the bytes delivered in its last completed direction) if at most 460, else 0, or 90 when none was seen.

**Poll size** (C6 `poll_size`) is computed at the chosen level with that level's earned round and cap, the turn fit in frames of that level, and pieces per frame of that level.

## 6. What the receiver asks for (C6 `rx_next`, extended)

After "peer done -> final ack" (which also records the peer's last message length):
1. lv = choose_level. If the last poll was for level 0 (patterns available), lv > 0 and ema is not valid or below -7: lv = 0. Then the deaf-rung rule.
2. Floor patterns as C6 (they now require lv = 0; the poll-every count is 12 instead of 4 when ema is valid, below -10 and I have no data).
3. n = poll size at lv; then the short-rung rule may move lv and n.
4. **Pattern above the floor**: with patterns available, lv > 0, lv = the level last asked and the level my decoder is on, n = the frames last asked, no STATUS since, at least one frame of the round seen, the round's loss (C6 frame count) at most the loss my last poll reported + 0.05, fewer than 4 patterns since the last poll and the peer's window not full: ACK when every frame including the last arrived, else BREAK.
5. Else a poll for lv, n.

A poll for frames moves my payload decoder to lv at once. A final ack (n = 0) names a level only as follows: S, when its idle rung (below) is above 0, names it and listens there (and remembers it as the level M's rounds now come on); else S, when the peer speaks the hint and my decoder is above 0, names the decoder's level.

**S's idle rung** (used for the final ack): 0 unless the peer speaks the hint, and 0 while (patterns available and (deaf or the last poll was for level 0)). Otherwise from the level M's rounds last came on (or choose_level if none), raised to the start level of min(last, ema) - 3 when ema is valid, my control is not on the floor and that level is allowed; then 0 if at most 1 or there is no guess of M's next message (section 5), else the short rung for that guess.

## 7. Scoring silences and probes

M, deciding after a poll above the floor that drew nothing at all (no frame, no control): if the polled level has sent >= 2 and delivery >= 0.5, and the ask-again bit is clear and the poll asked for frames: set the bit and repoll the same level and size, unscored. Otherwise clear the bit and, when no STATUS either: `silent_polls` += 2 (to at most 4), loss_est halfway to 1, and score the polled level as one frame lost. Hearing anything of the peer (frame, control or pattern) clears silent_polls except the ask-again bit; starting a new receive turn clears that bit.

An unanswered idle poll above the floor is scored as one frame lost on its level.

S, after a poll that asked M for a level M's rounds have not come on (`asked new`): at the end of that keydown it arms a fallback (timer W) at end + 1000 + 700 + 410 + round air(level asked, min(n + 1, peer cap)) + 200 + D(level asked). When it fires, in order: if my decoder is on 0 and the silence fallback is due, stay; else if my decoder and the last poll are both 0, I am deaf by SNR and patterns are available, stay; else if my decoder is on the level asked and that is not where M's rounds last came on: if that level is unscored, unprobed and not marginal, mark it probed at now (unscored); otherwise score the asked round as wholly lost; and listen again where M's rounds last came on. On S, timer F (armed on everything heard from M, at now + 90000) moves the decoder to the floor if it is elsewhere.

**Settling a held probe** (S, when answering M's round or REQ): for each level 1..6 that is unscored with probe_at set: if this is a REQ about a round of mine M missed (its keydown id equals the last round of M's I saw, and it named frames), clear probe_at (still untried); else unless the REQ names that level with frames, score it as one frame lost (and loss_est halfway to 1).

## 8. The sender above the floor

- **Level and size**: a poll with frames sets my round level to its level (forced to 0 while I transmit only MFSK, capped at the top) and size n. A final ack that names a level above 0 (and the peer speaks the hint) sets my level to it (size 1 if the level changed) and marks it as the level my rounds are heard on (`ok_lv`). Any poll of S's received by M sets ok_lv = the level of my last round; so does S on a poll while it waited for an answer to its round, and either end on a pattern that answers its round.
- **Round size**: my cap at my level when n exceeds it; M above the floor sends one frame more than asked when that finishes everything it holds (pieces still needed with margin plus what is unopened, (bytes + 4)/P with margin + 1, is more than n frames' worth and at most n + 1 frames').
- **Pattern answers above the floor**: after a round above the floor the sender waits for a pattern too. ACK: every block's need drops by the pieces of it this round carried; BREAK: by floor(that * (1 - reported loss)). Never below 0; blocks stay open until a poll retires them.
- **Unconfirmed fall back** (M): when its last round or both-ways keydown drew no answer, ok_lv is known, its last round's level differs from ok_lv, and it has not already fallen back since the last answer: go to ok_lv with one frame, once (reset by any answer). With that flag set the floor's silent-round limit is 1 instead of 6.
- **Inline poll**: a poll that goes with my round rides in its first frame when my level is above 0, a frame of that level holds 2 + 18 + 4 + 24 bytes (not the floor, not DATAC15), and ok_lv is my level. It is a segment header with K - 1 = 127 and count 1 (its last header bits are the first segment's flags, C4), then the 14 byte message; data segments follow. Otherwise the poll is a control frame first and the round follows 300 later in the same keydown (with my own keydown cap, the round is cut to what fits after the control frame; none: the poll alone).
- **Both ways in one exchange** (`both_ok(lv)`): lv > 0, my level > 0, neither control direction on the floor, loss_est < 0.3 and my reported loss < 0.3, and either an inline poll or at least one frame fits behind the control frame. The poll then says the round: h_level = my level, h_n = its frames, h_id = the poll id; hi and unopened as of after the round was cut.
- **Received both ways** (POLL with h_n > 0): M takes it as S's answer and its keydown's end as the end of the inline frame's keydown (its `left`), or now + 300 + round air(h_level, h_n) + 200. S anchors a both-ways answer there with D = max(control D, D(h_level)) (the inline end with D(h_level)), takes the poll's n and level for its own round, and expects h_n frames of h_level, all scored as that size.
- **S's both-ways answer**: with nothing to send, as an ordinary answer. Else: score M's round (if it had frames), deliver, ask as section 6 (final ack: level 0, n 0 and the idle rung; a pattern becomes a poll of the same level and size), level 0 while I am deaf and patterns are available, then the poll with my round.
- **M offering both ways** (from idle or after an answered round): only with an inline poll, the peer's direction done, the peer having data or data of it heard within 120000, and both_ok at the chosen level (0 while I am deaf with patterns): a both-ways keydown at the poll size and short rung for the expected answer. An ack M had planned (final, n = 0) becomes a both-ways keydown when data of its own came and both_ok holds. In m_decide_recv, with data of its own, a poll or pattern becomes a both-ways keydown when both_ok holds for its level (a pattern: the last level and size asked). A both-ways keydown that does not fit before S's next slot falls back to a plain poll when that can go at once. If it went and nothing came back, M treats its round as unanswered (C7 send) and the peer as done.
- An answer to a both-ways keydown with no round from a peer without data marks the peer's STATUS as seen.

## 9. Session (CALL, ACCEPT, start)

- **CALL**: the "transmits only MFSK" bit is clear. The first two CALLs (more for longer retry counts: half the retries, at most 4) go on DATAC16; then the floor of my bandwidth, and wider than 500 Hz, the floor and the 500 Hz MFSK in turn (floor, 500, 500, floor, ...). The wait after a CALL is the answer carrier's: DATAC16 8000; MFSK frame air + 10500. After the first two, an ACCEPT to a DATAC16 CALL may come on my floor.
- **ACCEPT (callee)**: from the CALL: my reading r. deaf = MFSK_TX if the caller transmits only MFSK, else SNR if r < -7 or the CALL came on MFSK. Start level for the caller's rounds = deaf ? 0 : start level(r) capped. The ACCEPT carries that level, the deaf flag, r, the nonce, my "only MFSK" bit (clear). It goes on the CALL's carrier, except a repeat of a control-mode CALL of the same session goes on the floor. Seed: piece size of that level (C9). My decoder for the caller's first round: the floor if the level is 0, else the level's mode; control always on DATAC16.
- **Caller on ACCEPT**: peer_deaf = the ACCEPT's flag; my rounds start at 0 if it is set, else at its level (capped). deaf = MFSK_TX if the callee transmits only MFSK, else set if my reading of the ACCEPT is below -7 or both the ACCEPT and my CALL were on MFSK; my start level for the callee's rounds (`snr_level`) = 0 if deaf, else start level of my reading. Seed: piece size of the ACCEPT's level.
- **Carousel start**: caller: master; round level = peer_level from the ACCEPT, one frame; last poll level = snr_level, size 1; P from the ACCEPT's level. Callee: P from the level it put in the ACCEPT; last poll = snr_level, size 1; decoder on 0 if deaf (with patterns) else that level; my rounds' level unknown until M's frames say (`tx_level` = -1: M's first poll or the idle rules set it; M with data first uses peer_level).
- **Control mode for session frames** (DISCONNECT): MFSK to a peer whose control is on the floor (section 4) or when I transmit only MFSK; after a lost-peer watchdog always DATAC16 (the peer always listens there).
- **Receive side**: the modem always runs a DATAC16 decoder (control frames) and one payload decoder on the mode the carousel binds (`bind_rx`: the level it last asked for, the floor on fallbacks). A data frame of any other level is dropped by the carousel; the carousel's own timers move the payload decoder back to the floor when M goes silent.
- **Drain budget**: 3 * (S's round at the slower of my round level and the last poll level with the peer cap + S's longest control answer + 1800 + 4500 + 1400).
- **Reported rate**: every payload frame on the air (each frame of a keydown about to be sent, each decoded data frame; never DATAC16) is reported to the host as `BITRATE (code) bps BPS`, code by mode: DATAC1 1, DATAC3 3, DATAC4 4, DATAC15 15, DATAC17 17, QAM16C2 25, DATAC17W 26, QAM16C2W 27, DATAN1 28, QAM16N1 29, QAM16N2 30, MFSK 100, MFSK 500 Hz 103, MFSK_W2 104 (any other 15); bps = round(bits per modem frame * 8000 / samples of one modem frame's burst).

## 10. Timing changes above the floor

These replace the floor-only values of C7/C8:
- S's control answer: 410 + (DATAC16 3740 or, if the keydown answered said "control-deaf", the floor air) + 200. Its longest: with the floor if patterns are available.
- M's keydown log entries: POLL D = 4500 if my control goes on the floor else 1000. ROUND: D of the round's mode, r = max(S's control answer for my bit, a pattern answer 1250). BOTH: r = control answer + 300 + S's round(lv, n), D = max(control D, D of my round's mode), no continuations; if my round turned out empty it is logged as a POLL. A pattern after a known round above the floor: r = S's round of the asked size, no continuations.
- While the peer's control comes on the floor, M listens on the floor after a ROUND, REQ or (for a level above 0) a BOTH keydown.
- Lengths: a POLL, REQ or DONE keydown is 110 + (DATAC16 or floor air) + 200; BOTH inline: as its round; BOTH with a control frame: 110 + control + 300 + the round that fits + 200.
- Slot period: r + d + (4500 with patterns else 1000) + 1400 + S's longest control answer.
- S's round fit and M's round fit (C6) use the gap and air of the round's level.
- M's idle poll: one frame at min(choose_level, the last poll's level) (0 while deaf with patterns); one level lower if that level was asked before and has delivered under half a frame; then the short rung for the expected answer.
- M decides "the peer's turn" after its round when the peer has data and (it has none or the turn quantum at my level has passed); the quantum and cap test in recv is skipped while both_ok holds at the last poll's level.
- An ack M chose waits up to 1000 for its application only when, besides C7's conditions, the ack could carry the data (both_ok at choose_level).

## 11. Test method

The `arq_oracle.c` driver compiles Mercury's own carousel from its tree; for this part it is driven with "not MFSK-only" (no CAR_DEAF_MFSK_TX at either end), a chosen ladder, start levels and an SNR per frame from the harness's channel model, so link adaptation can be compared action by action with our core (`mercury-arq-tool`) by `arq_diff.py`. Loopback sessions on the simulated audio channel at several SNRs check that fast levels are used at high SNR and the floor at low; `live_diff.py` runs a session against Mercury 1.9.26 over FIFO audio (offline, never keyed).

## 12. Mercury 1.9.27 (connect minor 3): what changed in this part

Read from Mercury 1.9.27, our words. The PSK waveforms are `MERCURY_SPEC_PSK.md`.

- **Rung 2** of the BW2300 and BW2750 ladders (and their "deep" forms) is PSK3, not DATAC4: table in section 1. BW500's rung 2 stays DATAC4. The wire carries a level, so the two ends must agree on the minor (`MERCURY_SPEC_CONNECT.md`): a minor 2 station would map level 2 to DATAC4 and lose every round there. PSK3's air is 4300 ms, payload 133, threshold -3.0 dB (section 2; measured 90 % at -4.5 dB burst S/N on white noise plus 1.5), BITRATE code 110. Everything else about a level (statistics, goodput, probing) is unchanged; on the ladder PSK3's threshold sits between MFSK_W2's and DATAC3's.
- **The short control frame.** A control frame off the floor goes on PSKC (1860 ms) instead of DATAC16 (3740 ms) when the peer hears me at 3.0 dB or more, else on DATAC16. "How the peer hears me" is section 2's reading (peer_db + (ema - peer_mine)); when that is unknown but the peer has reported a code (peer_ms set), the reported peer_db itself. Both decode on every control plane, so nothing on the wire says which one comes; a PSKC frame is a control frame of the control mode's size and counts as control (the "control-only" test of section 2 step 2, the control-deafness rules, the DATAC16-only rule of section 4 all apply to it as to DATAC16). The CONNECT (CALL and ACCEPT) stays on DATAC16 or the floor. Wherever section 1, 3 and 8 count the control frame's air (keydown cap behind a control frame, round plan lengths, `overhead`, the reply window), the PSKC air is used when that is the frame that goes.
- **An unsensed round.** A PSK decoder reports no sync: a frame is found only after it has ended (`MERCURY_SPEC_PSK.md` section 5). So for a time after my keydown, the peer's answer may be on the air with nothing to show for it, and I must not key over it. `unsensed_round_ms(c)`, in ms, 0 when it cannot come: the sum of two terms. (1) If the poll I last sent asked for n > 0 frames on a PSK3 level: the round's slot, LEAD_MAX + round air(level, n) + TAIL (the lead and tail allowances of the carousel's keydown, as a poll's answer slot is sized). (2) The peer's keydown may open with a PSKC control frame: when I am the caller, or my direction has something in flight (not idle), and the peer's control is not on the floor, and my own reading `ema` of the peer is not below 0.0 (3.0 minus a margin of 3.0; an unknown reading is not below) - the air of PSKC plus a chain gap (100). A caller idle with nothing in flight keys on its own timer outside the reply window, so it is excluded from term (2). Used wherever the channel is judged clear before an out-of-turn keydown: the clear time after my last keydown becomes its end + reply window + `unsensed_round_ms(c)` when that is later (the callee's ABORT DISCONNECT, the caller's DISCONNECT).
- **Lost-peer watchdog.** The 240 000 ms silence limit counts from the last frame heard; it is not earlier than a time at which my silence has moved my control to the floor and a floor poll has had a chance to reach the other end, which can lie past 240 000 when the silence fallback is long. Caller: heard + SILENT + exchange + D_MFSK + S_FALLBACK + exchange + poll, where exchange = a floor control frame + TG + D_MFSK + a floor control frame + 2 TURN_G + IDLE_POLL_MIN. Callee: later of (its last keydown's end + D_MFSK + SILENT + exchange) and (heard + S_FALLBACK), plus exchange + poll + D_MFSK. Not implemented by us in the first step (we end at 240 000), see the story.
- **Not on the wire, optional:** a data frame's spare room is filled with fixed pseudo-random bytes (after one zero segment header) instead of zeros: byte i of the room is a hash of i, `x = i * 0x9E3779B1; x ^= x >> 15; x *= 0x2C1B3C6D; x ^= x >> 12; byte = (x >> 8) & 255` (32 bit); receivers ignore it. A short message does not probe a rung within half the gate of its threshold when a better rung is measured and the backlog is small (`no_marginal_probe`): the level chosen is then the best measured one.
