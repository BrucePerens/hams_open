# HF propagation engines (vendored)

Both engines are product engines by Bruce's decision of 2026-12-05 (not test oracles). The licence verdicts are in
hams_com `night_shift_todo/` history (`propagation-point-to-point-voacap-style-predictions`) and in `LICENSING.md`.

| Directory | What | Upstream | Commit | Build |
|---|---|---|---|---|
| `voacapl/` | VOACAP (NTIA/ITS) Fortran port for GCC | github.com/jawatson/voacapl | `c12a98b348c39f36f2659b8b3aa97b86284c8a1d` | `build_voacapl.sh [PREFIX]` (gfortran) |
| `iturhfprop/` | ITU-R P.533-14 / P.372 and the `ITURHFProp` program, plus the P.533/P.1239 data | github.com/ITU-R-Study-Group-3/ITU-R-HF | `82017594a1c6cacfaa7e86954c4ae7b3a5825a3d` | `build_iturhfprop.sh [PREFIX]` (gcc) |

voacapl is the primary engine: the `propagation_predict` daemon in hams_com runs `PREFIX/bin/voacapl`.
ITURHFProp is a second opinion (cross-check tests and a possible later alternative).

## What was left out of the copies

- `voacapl/`: the upstream `.git` directory only. `COPYING` (NTIA/ITS notice and the CC0 grant) and `LICENSE` are kept
  verbatim, as are the two GPL-3 converters `voacapl/itshfbc/bin/dst/dst2csv.f90` and `dst2ascii.f90` (their source is
  kept because the upstream build files reference them; the GPL-3 text is in `../licenses/GPL-3.0.txt`).
- `iturhfprop/`: prebuilt binaries (`*.o`, `*.so`, Windows `.exe`/`.dll`, the `Bin/` and `Win32/` directories), editor
  caches, the 140 MB of `Data/Antenna` type-13 antenna files (not used by our runs), the P.372 `AtmosPlots` plotting scripts and the P.372 atmospheric-noise
  plot data. The data kept is what upstream's `make install` installs: `iturhfprop/P372/Data` (`COEFF01W..12W.txt`,
  `ionos01..12.bin`, `P1239-3 Decile Factors.txt`). The upstream README is `iturhfprop/README.upstream.md`.

Nothing in the source files was edited. Build scripts copy or configure out of tree, so the vendored trees stay clean.
