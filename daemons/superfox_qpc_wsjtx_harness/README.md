# WSJT-X oracle and benchmark for `superfox_qpc` (test only)

GPL-3.0-or-later, because `sfqpc_enc` is linked with WSJT-X code. Nothing here is linked into or shipped with any
product, and nothing here goes into the CC0 crate.

* `build_wsjtx_oracle.sh <wsjtx-source> <out>`: compiles WSJT-X's `sfrx`, `sftx`, `sfoxsim` and our `sfqpc_enc`
  from the official source (v3.3.0-beta11, commit d3603460ce6b92aa5e7c4968caf6ab897572f129) **without displaying
  it** (compiler output is discarded because diagnostics quote source).
* `sfqpc_enc.f90`: driver around their compiled encoder; the input of `superfox_qpc/tools/recover.py`.
* `bench.py`, `heldout.sh`, `cross_sfoxsim.sh`: the measurements in `superfox_qpc/README.md`.
