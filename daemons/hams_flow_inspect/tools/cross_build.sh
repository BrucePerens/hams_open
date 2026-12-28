#!/bin/sh
# Release builds for the prototype hosts: hams1 (x86_64), the Turris Omnia (armv7 musl hard-float, OpenWrt arm_cortex-a9_vfpv3-d16),
# aarch64, and the mips targets of hams-node (mips = ath79 big endian, mipsel = ramips/mt7621). Pure Rust plus libc (static except the mips targets), so rust-lld links without
# a C cross toolchain. The mips targets are tier 3: no prebuilt std, built from nightly's rust-src (`-Z build-std`). Output:
# and, being tier 3 with no self-contained musl, link with the OpenWrt SDK's gcc for that target (MIPSEL_LINKER / MIPS_LINKER, default the
# newest mipsel-/mips-openwrt-linux-musl-gcc under $AGENT_WORK/tools/openwrt-sdk; a target with no linker is listed SKIP).
# Output: $OUT/<target>/hams_flow_inspect, the layout the hams-flow-inspect package reads (HAMS_FLOW_INSPECT_DIST=$OUT).
set -eu
AGENT_WORK=${AGENT_WORK_ROOT:-$HOME/agent_work}
cd "$(dirname "$0")/.."
OUT=${OUT:-${CARGO_TARGET_DIR:-target}/dist}
for t in ${*:-x86_64-unknown-linux-musl armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl mips-unknown-linux-musl mipsel-unknown-linux-musl}; do
	var="CARGO_TARGET_$(echo "$t" | tr 'a-z-' 'A-Z_')_LINKER"
	case $t in
	mips-* | mipsel-*)
		pre=${t%%-*}
		eval "lk=\${$(echo "${pre}_LINKER" | tr a-z A-Z):-}"
		[ -n "$lk" ] || lk=$(ls $AGENT_WORK/tools/openwrt-sdk/*/staging_dir/toolchain-*/bin/$pre-openwrt-linux-musl-gcc 2>/dev/null | tail -1)
		[ -n "$lk" ] || { echo "SKIP $t no OpenWrt $pre musl gcc (set $(echo "${pre}_LINKER" | tr a-z A-Z))" >&2; continue; }
		# the SDK gcc wrapper wants STAGING_DIR; linked dynamically against the router's own musl (no static libunwind in the SDK)
		STAGING_DIR="${STAGING_DIR:-$(dirname "$(dirname "$(dirname "$lk")")")}" env "$var=$lk" cargo +nightly build -Z build-std=std,panic_abort --release --target "$t" ;;
	*) env "$var=rust-lld" RUSTFLAGS="-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static" cargo build --release --target "$t" ;;
	esac
	mkdir -p "$OUT/$t"
	cp "${CARGO_TARGET_DIR:-target}/$t/release/hams_flow_inspect" "$OUT/$t/"
	echo "$t $(wc -c < "$OUT/$t/hams_flow_inspect") bytes"
done
