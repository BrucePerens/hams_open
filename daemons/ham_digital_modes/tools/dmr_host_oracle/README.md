# dmr_host_oracle: MMDVMHost's DMR data coding as a test oracle (GPL, test only)

Everything here is GPL-2.0-or-later, because it is compiled with G4KLX's MMDVMHost
(https://github.com/g4klx/MMDVMHost, GPL-2.0). It is **not part of the ham_digital_modes crate** (excluded from the
package), nothing is linked into product code and no MMDVMHost source is stored here: `build.sh` fetches a pinned
commit into a directory you choose.

    tools/dmr_host_oracle/build.sh <mmdvmhost-source-dir> <out-dir>
    DMR_HOST_ORACLE_DIR=<out-dir> cargo test dmr_host_oracle

Without `DMR_HOST_ORACLE_DIR` the test prints a notice and passes.
