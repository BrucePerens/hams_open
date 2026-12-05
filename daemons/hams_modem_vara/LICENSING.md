# Licensing

- Last MIT-only state: hams_com commit `8ac20aca6b941b1ee1a49526ac7fdc82d1ad40c4` (#13281), the import of upstream
  xara-streisand 0.2.0, commit `b0b8a65e8528226b647735f3b453c16ce17c2c17` (2026-11-20). The code in `vendor/xara/` at that
  commit is identical to upstream and is MIT, (c) 2026 x0rro. The notice is `vendor/xara/LICENSE` (also in
  `THIRD_PARTY_NOTICES.md`).
- Every change after that commit is ours and is licensed AGPL-3.0-or-later (text: `LICENSE-AGPL-3.0`).
- The combined work is distributed under AGPL-3.0-or-later. MIT is compatible with that; the MIT notice must be kept
  with the code that came from upstream.
- Vendored files carry no per-file headers; `git log` after `8ac20aca6b` tells which changes are ours. The workspace
  `Cargo.toml` declares `AGPL-3.0-or-later AND MIT`.
- History: this tree was copied into hams_open from hams_com on 2026-12-05 without its git history, so the "which changes are ours" record
  is this list. Everything not listed is identical to upstream at b0b8a65 (the import, hams_com 8ac20aca6b).
  Changed after the import (AGPL-3.0-or-later):
  - `Cargo.toml`
  - `PROVENANCE.md`
  - `README.md`
  - `THIRD_PARTY_NOTICES.md`
  - `vendor/xara/crates/xara-arq/src/cq.rs`
  - `vendor/xara/crates/xara-arq/src/fm/adapt.rs`
  - `vendor/xara/crates/xara-arq/src/fm/session.rs`
  - `vendor/xara/crates/xara-arq/src/hf/frames.rs`
  - `vendor/xara/crates/xara-arq/src/hf/session.rs`
  - `vendor/xara/crates/xara-arq/src/host.rs`
  - `vendor/xara/crates/xara-arq/src/kiss.rs`
  - `vendor/xara/crates/xara-arq/src/link.rs`
  - `vendor/xara/crates/xara-arq/tests/fm_lab_replay.rs`
  - `vendor/xara/crates/xara-arq/tests/fm_link.rs`
  - `vendor/xara/crates/xara-arq/tests/fm_session.rs`
  - `vendor/xara/crates/xara-arq/tests/fm_vectors.rs`
  - `vendor/xara/crates/xara-arq/tests/golden/fm_link.txt`
  - `vendor/xara/crates/xara-arq/tests/golden/hf_link.txt`
  - `vendor/xara/crates/xara-arq/tests/hf_timing.rs`
  - `vendor/xara/crates/xara-arq/tests/link.rs`
  - `vendor/xara/crates/xara-arq/tests/session.rs`
  - `vendor/xara/crates/xara-host/src/lib.rs`
  - `vendor/xara/crates/xara-host/src/server.rs`
  - `vendor/xara/crates/xara-host/tests/cross_protocol.rs`
  - `vendor/xara/crates/xara-host/tests/response.rs`
  - `vendor/xara/crates/xara-phy/Cargo.toml`
  - `vendor/xara/crates/xara-phy/src/decode.rs`
  - `vendor/xara/crates/xara-phy/src/fm/code.rs`
  - `vendor/xara/crates/xara-phy/src/fm/ctrl.rs`
  - `vendor/xara/crates/xara-phy/src/fm/rx/receiver.rs`
  - `vendor/xara/crates/xara-phy/src/fm/tx.rs`
  - `vendor/xara/crates/xara-phy/src/hf/ctrl.rs`
  - `vendor/xara/crates/xara-phy/src/hf/frame.rs`
  - `vendor/xara/crates/xara-phy/src/hf/level.rs`
  - `vendor/xara/crates/xara-phy/src/hf/mod.rs`
  - `vendor/xara/crates/xara-phy/src/hf/rx/ctrl.rs`
  - `vendor/xara/crates/xara-phy/src/hf/rx/fsk.rs`
  - `vendor/xara/crates/xara-phy/src/hf/rx/receiver.rs`
  - `vendor/xara/crates/xara-phy/src/hf/tx.rs`
  - `vendor/xara/crates/xara-phy/src/lib.rs`
  - `vendor/xara/crates/xara-phy/src/turbo/engine.rs`
  - `vendor/xara/crates/xara-phy/tests/frames.rs`
  - `vendor/xara/crates/xara-phy/tests/key_2027.rs`
  - `vendor/xara/crates/xara-phy/tests/levels.rs`
  - `vendor/xara/vectors/host/command_replies.json`
  - `vendor/xara/vectors/host/commands.json`
  Added after the import (ours, AGPL-3.0-or-later):
  - `LICENSE-AGPL-3.0`
  - `LICENSING.md`
  - `hfinterop_kit.sh`
  - `vendor/xara/crates/xara-arq/tests/cq_hostile.rs`
  - `vendor/xara/crates/xara-arq/tests/fm_aes.rs`
  - `vendor/xara/crates/xara-arq/tests/format_listen_set.rs`
  - `vendor/xara/crates/xara-arq/tests/format_no_tables.rs`
  - `vendor/xara/crates/xara-arq/tests/format_session.rs`
  - `vendor/xara/crates/xara-arq/tests/fuzz_more.rs`
  - `vendor/xara/crates/xara-arq/tests/session_fuzz.rs`
  - `vendor/xara/crates/xara-host/tests/fuzz_commands.rs`
  - `vendor/xara/crates/xara-phy/src/format.rs`
  - `vendor/xara/crates/xara-phy/tests/fuzz_receivers.rs`
  - `vendor/xara/crates/xara-phy/tests/level_noise.rs`
  - `vendor/xara/crates/xara-phy/tests/y2027_folder.rs`
  - `vendor/xara/crates/xara-phy/tests/y2027_per_object.rs`
