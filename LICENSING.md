# Licensing

This repository is **not uniformly licensed**. Most of it is AGPL-3.0-or-later, but a couple of
real, deliberate exceptions exist (different license families entirely, not AGPL variants), plus
some real gaps. This document exists so nobody has to guess, or assume the majority license
applies everywhere it doesn't. When in doubt, the license header at the top of the actual file
governs, not this summary.

Full license texts are in [`licenses/`](licenses/): [`AGPL-3.0.txt`](licenses/AGPL-3.0.txt),
[`GPL-2.0.txt`](licenses/GPL-2.0.txt), [`GPL-3.0.txt`](licenses/GPL-3.0.txt), [`LGPL-3.0.txt`](licenses/LGPL-3.0.txt). LGPL-3.0 is short
because it's legally an addendum to GPL-3.0 ("this version of the GNU Lesser General Public
License incorporates the terms and conditions of version 3 of the GNU General Public License,
supplemented by the additional permissions listed below") -- both files apply together wherever
a file is marked LGPL-3.0-or-later.

`hams_shared/` is an ordinary subdirectory. Until 2026-12-29 it was a separate repository
(`github.com/BrucePerens/hams_shared`) included as a git submodule; its history was merged in with
the files. Its files carry whatever license their own headers state, same as everything else here.

## Survey (as of 2026-08-25)

File counts (not header occurrences -- one file, one header) from `SPDX-License-Identifier` (the standard machine-readable license tag, from the Software Package Data Exchange)
across the tracked source tree (`*.py`, `*.pyi`, `*.rs`, `*.xml`, `*.js`, `*.ts`):

| License | File count | Where |
|---|---|---|
| AGPL-3.0-or-later | 275 | The default across every Odoo addon module (models, controllers, views), including `compliance/` |
| LGPL-3.0-or-later | 7 | `daemons/ham_digital_modes/` only (as of that survey; since 2026-12-05 only the Codec2 port keeps LGPL, see the dated note below) |
| GPL-3.0-or-later | 4 | `hams_shared/tools/odoo_mypy_plugin.py`, its test, and `hams_shared/tools/odoo_type_stubs/odoo/*.pyi` |
| No SPDX header | 226 of 461 `.py` files | See "Unlabeled files" below |

**AGPL-3.0-or-later** is the default, and as of 2026-08-25 the *only* AGPL variant used anywhere
in this repo: this is a network-accessed Odoo application, and the AGPL's network-copyleft clause
is the deliberate choice for that reason. If a file has no header and its containing module's
other files are AGPL-3.0-or-later, treat it as AGPL-3.0-or-later -- but the correct fix, when you
touch such a file, is to add the real header rather than lean on that assumption indefinitely
(see "Unlabeled files" below).

**`compliance/` was previously AGPL-3.0-only** -- narrower than the rest of the repo on purpose,
since it handles legal/compliance pages and data. That carve-out was deliberately reversed on
2026-08-25: running a second AGPL variant for one module wasn't worth the ongoing inconsistency
it caused (headers within the same file sometimes disagreeing with each other on which variant
applied). `compliance/` is AGPL-3.0-or-later now, same as everything else.

**`daemons/rsp_open/` (the open driver for the SDRplay RSP2pro software-defined radio receiver, added 2026-10-25) is AGPL-3.0-or-later**,
the repository default, in every file's SPDX header and in its `Cargo.toml` `license` field. Not
counted in the 2026-08-25 survey table above.

**`hardware/panasonic_cf19/` (Debian packages for the Panasonic Toughbook CF-19, added 2026-10-27)
is GPL-3.0-or-later, except `driver/panasonic-hbtn.c`, which is GPL-2.0-only.** It is a standalone
Debian source package, not an Odoo addon. The driver is a Linux kernel module reworked from the
2012 `panasonic-hbtn` driver by Heiher, itself derived from the kernel's `panasonic-laptop.c`
by John Belmonte; those sources state version 2 of the GPL only and no "or later", so the
reworked file keeps GPL-2.0-only (full text in [`licenses/GPL-2.0.txt`](licenses/GPL-2.0.txt)).
Everything else there (the GNOME Shell extension, which runs inside the GPL-2.0-or-later GNOME
Shell, the udev rule, the Debian packaging) is GPL-3.0-or-later rather than the repository's
AGPL-3.0-or-later default, because none of it is a network service. `pipewire/analog-output-speaker.diff`
is a patch against a file of PipeWire's `pipewire-bin` package (LGPL-2.1-or-later, from PulseAudio)
and contains lines of that file as context; `debian/copyright` records this. Not counted in the
2026-08-25 survey table above.

**`hardware/panasonic_fz_g1/` (shell scripts and Debian packaging for the Panasonic Toughpad FZ-G1, added 2026-10-28) is GPL-3.0-or-later**, for the
same reason as `hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/convertible_power/` (TLP and UPower settings, a user service and Debian packaging, added 2026-10-29) is GPL-3.0-or-later**, for the same
reason as `hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/hp_spectre_x360_16/` (Debian packaging and a TLP settings file for the HP Spectre x360 16, added 2026-10-29) is GPL-3.0-or-later**, for the same
reason as `hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/hp_notebook_81ff/` (Debian packaging and settings files for the HP Notebook board 81FF, added 2026-10-29) is GPL-3.0-or-later**, for the same
reason as `hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/lenovo_thinkpad_t430/` (Debian packaging and settings files for the Lenovo ThinkPad T430, added 2026-11-05) is GPL-3.0-or-later**, for the same
reason as `hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/lenovo_thinkpad_yoga_11e/` (Debian packaging and settings files for the Lenovo ThinkPad Yoga 11e, added 2026-11-05) is GPL-3.0-or-later**, for the same
reason as `hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/grub_large_console/` (a shell script and Debian packaging, added 2026-10-29) is GPL-3.0-or-later**, for the same reason as
`hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/lenovo_yoga_c940_14iil/` (Debian packaging, a TLP settings file and a check script for the Lenovo Yoga C940-14IIL, added 2026-10-31) is GPL-3.0-or-later**, for the same reason as
`hardware/panasonic_cf19/`. Not counted in the 2026-08-25 survey table above.

**`hardware/convertible_helper/` (a user service and udev rule for convertible laptops, added 2026-10-28) is GPL-3.0-or-later**, for the same reason as
`hardware/panasonic_cf19/`: it is a desktop-side tool, not a network service. Not counted in the 2026-08-25 survey table above.

**`daemons/ham_digital_modes/` is AGPL-3.0-or-later** (changed 2026-12-05; it was LGPL-3.0-or-later throughout) -- a standalone Rust daemon (PSK31/FT8/WSPR decoding, AMBE, D-STAR), not an
Odoo addon. The Codec2 port lives in its own crate, **`daemons/ham_codec2/` (LGPL-2.1-only**, the license of the Codec2 project it follows), which `ham_digital_modes` depends on and re-exports; the separate `daemons/codec2_3200_capi/` C wrapper is also LGPL-2.1-only and depends only on `ham_codec2`. `vendor/` code keeps its own license. The AMBE/D-STAR code is our
own, informed by ISC-licensed mbelib and the TIA-102.BABA standard, so it is AGPL like the rest. FT8/FT4 are our own code; `daemons/ham_digital_modes/tools/ft8_lib_oracle/` holds MIT ft8_lib and our C wrapper over it (`shim.c`, AGPL-3.0-or-later) as a test oracle only, never built into the crate.

**`daemons/ham_psk31/` is LGPL-3.0-or-later** (Bruce, 2026-12-26): the PSK31 encoder and decoder, split out of `ham_digital_modes`, which re-exports it. It is LGPL so that the BSD-like attestation-subcarrier code, including a demonstration listening program, can use it; it has no runtime dependencies. With the Codec2 port, it is an exception to the AGPL default.

**mbelib-derived AMBE code.** `daemons/ham_digital_modes/src/ambe/` modules (notably `float/dstar`, `float/ambe_plus_2`, the fixed ports built on them, and tables generated from mbelib's constants) were traced from or use data of mbelib, which is ISC-licensed (permissive). They are AGPL-3.0-or-later, with mbelib's ISC copyright and permission notice kept in `daemons/ham_digital_modes/NOTICE-mbelib.md` and a pointer line in each such file.

**Dated note, 2026-12-05 (Bruce).** The Codec2 port was licensed like the original Codec2 as a courtesy to
the Codec2 team. That choice was never meant to carry LGPL over the rest of the repository, so everything in
`ham_digital_modes` that was LGPL-3.0-or-later and is not part of the Codec2 port (or derived from someone
else's LGPL code) is now AGPL-3.0-or-later, the repository default. Mentions of LGPL elsewhere in the repo
(deny.toml allow-lists, Hamlib/libperseus/libusb notes, the PipeWire patch) describe third-party code and are
unchanged.

**`daemons/hams_modem_vara/` is "AGPL-3.0-or-later AND MIT"** (its `Cargo.toml` license field) -- the VARA-compatible modem for the
relay, a standalone Rust cargo workspace beside `ham_digital_modes`, not an Odoo addon. `daemons/hams_modem_vara/vendor/xara/` holds four crates (xara-phy,
xara-arq, xara-host, xara-testkit) and test vectors imported from xara-streisand 0.2.0 (MIT, copyright (c) 2026 x0rro; the notice is
`vendor/xara/LICENSE` and `THIRD_PARTY_NOTICES.md` and must stay with that code). Files changed or added after the import are
AGPL-3.0-or-later (`LICENSE-AGPL-3.0`); `daemons/hams_modem_vara/LICENSING.md` lists which, and `PROVENANCE.md` says where it came from.
The vendored files carry no per-file SPDX headers, so they are not in the 2026-08-25 survey table above. This is a deliberate MIT
exception inside the AGPL tree: MIT is compatible with AGPL, and the combined work is AGPL-3.0-or-later.

**The mypy Odoo-awareness tooling is GPL-3.0-or-later**, not AGPL-3.0-or-later like the rest of
`hams_shared/tools/`. This was a deliberate, one-off choice, not a mistake left uncorrected: an
early draft of the accompanying type stub was assembled by directly reading a real, existing
GPL-3.0-licensed public project's stub files for reference before an original implementation was
written and the reference-derived files deleted; out of caution the *tool itself* (not just the
stub) was kept GPL-3.0-or-later rather than reverted to this repo's usual AGPL-3.0-or-later. It is
dev-time tooling (a mypy plugin, never deployed or run as a network service), so AGPL's network
clause was never relevant to it either way.

## Vendored third-party assets

`external/` hosts locally-served copies of third-party JavaScript/ML libraries, mostly fetched by
`external/fetch_assets.py` rather than committed by hand. None of these are AGPL/GPL/LGPL --
verified against each project's own published `package.json` `license` field, not assumed:

| Library | Version | License |
|---|---|---|
| Leaflet.js | 1.9.4 | BSD-2-Clause |
| Transformers.js (`@xenova/transformers`) | 2.16.1 | Apache-2.0 |
| D3.js | 7.9.0 | ISC |
| topojson-client | 3.1.0 | ISC |
| `@noble/curves`, `@noble/hashes`, `@noble/ciphers` | 2.3.0 | MIT |

See `external/README.md` for full detail per library, including a real, open gap found while
verifying this: D3.js and topojson-client aren't wired into `fetch_assets.py` like the others are,
and the currently-vendored files don't byte-match a fresh download of the same published version
-- not yet resolved.

**Two C libraries vendored for the Codec2 and FT8 work (`daemons/ham_digital_modes/tools/ft8_lib_oracle/` and `daemons/ham_codec2/vendor/`) are missing from the table above
because that table was scoped to `external/`'s own JS/ML assets -- added here 2026-09-04 while
vendoring a second one, a real pre-existing gap for the first, not a new omission:**

| Library | License | Notes |
|---|---|---|
| `ft8_lib` | MIT (`daemons/ham_digital_modes/tools/ft8_lib_oracle/ft8_lib/LICENSE-MIT`) | Test oracle only (not built into the crate since FT8/FT4 became our own code) |
| `codec2-mod` | **Not uniform** -- LGPL-2.1-only for most of the tree, but its bundled KISS FFT (`src/kiss_fft.c`, `src/kiss_fftr.c`, `inc/kiss_fft.h`, `inc/kiss_fftr.h`, `inc/kiss_fft_log.h`, `inc/_kiss_fft_guts.h`) is separately BSD-3-Clause per its own SPDX headers | M17 project's Codec2 3200bps fork, itself derived from David Rowe's LGPL-2.1-only `drowe67/codec2` (checked directly against that project's own file headers, not assumed); see `daemons/ham_codec2/vendor/codec2-mod/VENDORED_FROM.md` for the exact commit and the full per-file license breakdown, and `docs/references/CODEC2_MOD_FIXED_POINT_PLAN.md` for the fixed-point analysis it supports |

`ft8_lib` (MIT) is straightforwardly compatible with this crate's own AGPL-3.0-or-later: keeping it as a test oracle
preserves its license file unmodified rather than relicensing it, the same relationship `external/`'s
table above has with the rest of this repo's AGPL-3.0-or-later.

**`codec2-mod`'s LGPL-2.1-only portion is a real, open compatibility question, not yet resolved**:
LGPL-2.1-only code (no "or later version" grant) is not automatically combinable into an
LGPL-3.0-or-later work -- this isn't a formality, it's the specific reason this project's own choice
of LGPL-3.0-or-later for the Codec2 port (see above) is not guaranteed to extend to Codec2-mod-derived code. Not yet a
real problem, since nothing in `daemons/ham_codec2/vendor/codec2-mod/` is linked into this crate's build (see
`vendor/codec2-mod/VENDORED_FROM.md`) -- but whoever writes an actual fixed-point implementation
informed by this vendored reference needs to resolve it deliberately (most likely: treat the
vendored tree as reference-only and write genuinely independent new code, not a derivative one)
rather than assume vendoring already settled it.

**`ham_digital_modes::mercury` data tables derived from codec2 (2026-12-05).** `daemons/ham_digital_modes/src/mercury/data/`
holds the nine LDPC parity tables (`mercury_ofdm_H_*.txt`, `mercury_ofdm_HRA_56_56.txt`) and the five transmit filter
prototypes (`mercury_ofdm_filters.txt`). Their values come from codec2's published code and filter tables (codec2 is
LGPL-2.1-only, the same upstream as `codec2-mod` above), extracted by `tools/mercury_oracle/extract_ldpc.py` in the hams.com
repository. They keep their upstream license (LGPL-2.1-only), like the other code derived from third-party LGPL source in this
crate. The filters are also Hamming-windowed sinc designs reproducible from the formula. The rest of the Mercury modem
(`src/mercury/*.rs`, the examples, the tests) is our own code, AGPL-3.0-or-later.

**Two Mercury data tables.** `daemons/ham_digital_modes/src/mercury/data/mercury_ldpc_8_16.txt` (the rate 8/16 LDPC
parity-check graph) and `mercury_nav_tones.txt` (the twelve NAV tone lists) hold values taken from Mercury 1.9.26
(Rhizomatica, GPL-3.0; `modem/mfsk/mfsk_ldpc_8_16.c` table `C_8_16` and `modem/mfsk/mfsk.c` `mfsk_nav_tones`). They are not
copyrightable under 17 U.S.C. 102(b); to the extent any copyright applies, they are licensed AGPL-3.0-or-later.

## HF propagation engines (`engines/`, 2026-12-06)

Vendored with Bruce's approval of 2026-12-05; both are run by our own server code as separate programs. Details and
upstream commits in `engines/README.md`.

| Component | Where | License | Notes |
|---|---|---|---|
| VOACAP (NTIA/ITS), the `voacapl` GCC port | `engines/voacapl/` | US-government work (NTIA/ITS notice in `COPYING`: no objection to use for any purpose; keep the disclaimer text) | Watson's port changes are CC0 (`COPYING`). Coefficient and data files under `itshfbc/` fall under the same notice (`debian/copyright`, `Files: *`). Running it as a commercial service is allowed. |
| `dst2csv.f90`, `dst2ascii.f90` | `engines/voacapl/voacapl/itshfbc/bin/dst/` | GPL-3.0 | Output converters, not the engine; unmodified source kept. The build script builds them with the rest; the daemon does not run them. |
| ITURHFProp, P.533, P.372 and the P.1239 / ionospheric data | `engines/iturhfprop/` | ITU-R Study Group 3 terms: usable by implementers "free from any copyright assertions", provided as is (`iturhfprop/README.upstream.md`, end of file) | No licence file and no non-commercial clause; the data files have no separate terms. |

## `daemons/superfox_qpc/` (CC0-1.0, 2026-12-24)

A public domain exception: the SuperFox error correcting code, with its own `LICENSE` (CC0 1.0) and SPDX headers. It
must not depend on or copy AGPL or GPL code. CC0 grants no patent rights. Its test harness,
`daemons/superfox_qpc_wsjtx_harness/`, is GPL-3.0-or-later because one driver there is linked with WSJT-X.

## Unlabeled files

Just under half of this repo's Python files (226 of 461) carry no `SPDX-License-Identifier` at
all. This is a real gap, not a second license category -- an unlabeled file's actual license is
ambiguous, not silently AGPL, even though AGPL-3.0-or-later is far and away the most likely intent
given the surrounding codebase. Only 2 of the ~25 addon modules (`hams_s3`, `ses_webhook`) even
carry a `license` key in their own `__manifest__.py`. If you're relying on a specific file's
license for anything that matters (packaging, distribution, a legal question), check that file's
own header first rather than this document's aggregate counts, and if it has none, that's worth
flagging or fixing rather than assuming.

## Adding a new file

Add an `SPDX-License-Identifier` header. Match whichever license already governs the directory
you're adding to (check a sibling file); if there isn't one, use AGPL-3.0-or-later, this
repository's default, and say so explicitly rather than leaving the file unlabeled.

## openwrt/

`openwrt/hams-node/`, `openwrt/luci-app-hams-node/` and `openwrt/feed/` (the AREDN/OpenWrt gateway package and its feed tooling) are **GPL-2.0-or-later**, matching OpenWrt package
feeds; their files carry `SPDX-License-Identifier: GPL-2.0-or-later`.

**`daemons/ham_clear_tls/` is "MIT OR Apache-2.0"** (Bruce, 2027-01-01): the authenticated, unencrypted TLS library for amateur
software, published to crates.io so that any program may use it. It has its own `LICENSE-MIT`, `LICENSE-APACHE` and SPDX headers,
and must not depend on or copy AGPL or GPL code. This exception covers that directory only.

**`daemons/ham_clear_ssh/` (added 2026-12-25) is AGPL-3.0-or-later** pending Bruce's choice of a licence for the published amateur
libraries. **`daemons/ham_clear_ssh/vendor/russh/` is russh 0.67.1, Apache-2.0**, with the change in
`daemons/ham_clear_ssh/patches/001-hams-clear.patch`.

**`hardware/rig_interface/` (breadboard design documents, added 2026-12-27) is AGPL-3.0-or-later** with the hardware preface at the top of each.
