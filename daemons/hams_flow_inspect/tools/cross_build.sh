#!/bin/sh
# Static release builds for the prototype hosts: hams1 (x86_64), the Turris Omnia (armv7 musl hard-float, OpenWrt arm_cortex-a9_vfpv3-d16)
# and aarch64. Pure Rust plus libc, so rust-lld links without a C cross toolchain. Output: $OUT/<target>/hams_flow_inspect.
set -eu
cd "$(dirname "$0")/.."
OUT=${OUT:-${CARGO_TARGET_DIR:-target}/dist}
for t in ${*:-x86_64-unknown-linux-musl armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl}; do
	var="CARGO_TARGET_$(echo "$t" | tr 'a-z-' 'A-Z_')_LINKER"
	env "$var=rust-lld" RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes" cargo build --release --target "$t"
	mkdir -p "$OUT/$t"
	cp "${CARGO_TARGET_DIR:-target}/$t/release/hams_flow_inspect" "$OUT/$t/"
	echo "$t $(wc -c < "$OUT/$t/hams_flow_inspect") bytes"
done
