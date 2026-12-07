// SPDX-License-Identifier: LGPL-2.1-only
//! Independent Rust port of Codec2 (3200 and 1600 bit/s). Licensed LGPL-2.1-only like the Codec2
//! project it follows. With `--no-default-features` only the fixed-point path is built, as `no_std`.
#![cfg_attr(not(feature = "std"), no_std)]

pub mod codec2_1600;
pub mod codec2_3200;
