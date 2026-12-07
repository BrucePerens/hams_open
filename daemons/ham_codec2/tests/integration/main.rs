// SPDX-License-Identifier: AGPL-3.0-or-later
//! All integration tests of this crate in one test binary (one link step instead of 7); each old test file is a module.

mod codec2_3200_16k_fixed_vs_float;
mod codec2_3200_decoder_golden_hash;
mod codec2_3200_encoder_golden_hash;
mod codec2_3200_encoder_vs_reference;
mod codec2_3200_fixed_no_float_tokens;
mod codec2_3200_no_std_build;
mod codec2_riscv32_bench_qemu;
