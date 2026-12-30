# mmdvm_oracle: MMDVM firmware as a host test oracle (GPL, test only)

Everything in this directory is GPL-2.0-or-later, because it is compiled with G4KLX's MMDVM firmware
(https://github.com/g4klx/MMDVM, GPL-2.0). It is **not part of the ham_digital_modes crate**: it is excluded from the
package (`exclude` in Cargo.toml), nothing here is linked into or shipped with product code, and no MMDVM source is
stored in this repository. `build.sh` fetches it at a pinned commit into a directory you choose. Software only: no
radio or hardware.

    tools/mmdvm_oracle/build.sh <mmdvm-source-dir> <out-dir>   # clones the source there if it is missing
    MMDVM_ORACLE_DIR=<out-dir> cargo test mmdvm_oracle

`mmdvm_nxdn` receives through the firmware's matched filters (the ones `IO.cpp` uses without `USE_NXDN_BOXCAR`):
with its default one-symbol boxcar it sliced one symbol of our test call wrong.

`build.sh` also fetches G4KLX's MMDVMHost (GPL-2.0, pinned, into `<mmdvm-source-dir>-host` or its third argument)
for `mmdvmhost_p25` and `mmdvmhost_nxdn`: the host program's Project 25 and NXDN coding, used to check ours bit
for bit. `host/` holds its harness and a silent logging stand-in.

Without `MMDVM_ORACLE_DIR` the tests print a notice and pass.

Stand-ins for the hardware: `stubs/` has the serial port (prints what the host would receive), the sample I/O (keeps
what would go to the DAC, at the default TX level) and the few CMSIS-DSP functions used. The receive side applies
MMDVM's own Gaussian receive filter (its coefficients are taken from IO.cpp at build time); the DC blocker is not
modelled.

MMDVM's 4FSK baseband is inverted against the symbol table of the standards (its sync words give dibit 01, symbol +3,
a negative sample), and the host's default `TXInvert` turns it back at the DAC. `mmdvm_ysf` and
`mmdvm_dmr` do the same on both sides, so the samples it takes and gives are frequency deviation as the standards have it.
