# Provenance

- Moved (Bruce, 2026-12-05) from the private hams_com repository, `daemons/hams_modem_vara/` at hams_com commit `a66eaae7c2`, to hams_open
  `daemons/hams_modem_vara/` as a plain copy (hams_com's per-change history stays in hams_com; `LICENSING.md` lists the files that differ from the
  MIT import, which is what that history was used for). Not moved: the four recordings of real VARA HF 4.9.1 to 4.9.3 made in a closed sound
  loop (`xara-phy/tests/fixtures/*.wav`) and the four tests that read them (`vara_hf493_clips.rs`, `y2027_connect.rs`, `y2027_cq.rs`,
  `y2027_vara_files.rs`): captures of the proprietary program are not published here. They and their tests live in hams_com
  (`daemons/hams_modem_vara_recordings/`), which builds against this crate.

- Source: https://github.com/Tom-Neverwinter/xara-streisand, release 0.2.0, commit `b0b8a65` (2026-11-20), cloned read-only
  under `/storage/agent_work/xara_src/Tom-Neverwinter_xara-streisand`. It is a fork of xara (x0rro, MIT, withdrawn by its
  author; the notice is the file README.md of the x0rro clone), through anelson/xara and 9M2PJU/xara.
- Imported into `vendor/xara/`, unchanged except for the workspace `Cargo.toml` (members, no `xara`/`xara-ui`, no audio-backend dependencies):
  `crates/xara-phy`, `crates/xara-arq`, `crates/xara-host`, `crates/xara-testkit`, `vectors/`, `rustfmt.toml`, `Cargo.lock`
  (as a starting point), `LICENSE`.
- Not imported (yet): `crates/xara` (CLI, audio backends, PTT, CAT, station glue), `crates/xara-ui` (web UI), `android/`,
  `lab/`, `docs/`. The station glue is the next import; the relay supplies audio and keying, so the audio, PTT and CAT code
  is not wanted.
- Licence: MIT, copyright (c) 2026 x0rro. The notice is `vendor/xara/LICENSE` and in
  `THIRD_PARTY_NOTICES.md`. Changes after the import are AGPL-3.0-or-later; see `LICENSING.md`.
- Upstream states a "clean sources only" rule (CONTRIBUTING.md): nothing derived from disassembling VARA; VARA's published
  documents, signals anyone may receive and lab loopback only. We cannot verify that independently; it is recorded here as
  upstream's claim.
- Later changes to these files are ours and are made in this tree; they are not sent upstream (there is no upstream
  maintainer: x0rro withdrew it).
- Ours: `xara-host` `http_request_line` (used by the command, data and KISS ports) now also refuses a request line that
  has no line end yet in the first read, because a web page picks the URL and can make the line longer than the first
  read (or than the command-line limit); the command port checks its first read like the other two.
- Ours: `xara-arq` `cq::parse` refuses a CQ frame whose call has a symbol outside the call alphabet, a space inside, or
  no characters; it used to drop the bad symbols and hand a shortened or space-containing call to the `CQFRAME` host line.
- Ours: `xara-arq` FM `on_record0` no longer answers a connect request that has the AES flag set; it used to connect and
  report an unencrypted link while the peer sent ciphertext.
- Ours: added tests only (`xara-arq/tests/fuzz_more.rs`, `session_fuzz.rs`, `xara-host/tests/fuzz_commands.rs`): random and
  mutated input into every over-the-air and client-facing decoder, and random events into the HF and FM sessions.
- Ours (Bruce, 2026-12-05): registration is gone. Upstream capped an unregistered station (HF level 4, FM level 2), turned its
  compression off and refused an unregistered caller's connect through a digipeater; `HostSettings.registered` switched this on.
  We have no such state: every station runs the full speed of its mode, always sends the registered flag (HF header bit 0, FM
  Record 0 bit 2) and uses the configured compression. What the flag does on the air: a peer's flag is only reported to the
  host (`LINK REGISTERED` / `LINK UNREGISTERED`, as `HostEvent::Registered`); it no longer changes our level, compression or
  routing. `HostSettings.level_cap` (default none) is not a licence cap; tests set it to replay recordings of a capped VARA.
  Recorded-VARA vectors of unregistered stations are kept and replayed with that cap.
- Ours: added tests only (`xara-phy/tests/level_noise.rs`): every level of HF 500/2300/2750, SAT and FM narrow/wide through white noise, decoding 3 dB above its table threshold and not 6 dB below it.
