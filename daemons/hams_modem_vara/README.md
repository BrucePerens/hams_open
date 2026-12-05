# hams_modem_vara

The VARA-compatible modem core for the relay's supervised modem process (`hams-modem-vara`, next to `hams-modem-mercury`).
Lives in hams_open (moved from hams_com 2026-12-05; see PROVENANCE.md). The relay plan is the proposal VARA_COMPATIBLE_MODEM in the hams_com repository. Not wired into the relay yet.

The imported code is third-party and lives under `vendor/xara/` (the repository convention for vendored code): four library crates from xara-streisand 0.2.0 (MIT, copyright 2026 x0rro). Where they come from is in `PROVENANCE.md`; the licence text is in `vendor/xara/LICENSE` and `THIRD_PARTY_NOTICES.md`. Our own code (the process crate) will live in `crates/`.

| crate | what |
|---|---|
| `xara-phy` | DSP: coding, turbo decoder, OFDM/FSK/PSK modulation and receivers, VARA HF and FM |
| `xara-arq` | sans-I/O ARQ state machines, compression, AX.25/KISS, broadcasts |
| `xara-host` | the VARA command/data (8300/8301) and KISS TCP servers |
| `xara-testkit` | test-only helpers (JSON reader, SHA-256, sockets) |

`vendor/xara/vectors/` holds the recorded test vectors the tests replay. Run the tests with `cargo test --workspace` in this directory; no
sound card or radio is used and nothing is transmitted.

## Interoperability with other implementations (hfinterop)

[hfinterop](https://github.com/sstjohn/hfinterop) (AGPL-3.0) runs VARA sessions between independent implementations over generated
PCM, with no radio. `hfinterop_kit.sh` builds a git mirror of xara-streisand `b0b8a65` (the commit our crates came from, and the one
hfinterop's `xara-streisand` kit pins) with our four crates laid over it, so that kit builds our code; the script's header has the
commands. hfinterop 0.3.4's matrix hooks anchor on a line our `TxBuf::second_only` fix changed, so its matrix_native.py script needs that
one anchor accepted in our bounded form before setup succeeds.
