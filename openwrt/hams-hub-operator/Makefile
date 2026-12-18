# SPDX-License-Identifier: GPL-2.0-or-later
# hams-hub-operator: the hub operator's offline tools (HAM-0026) for the stock AREDN image of one target: hams_hub_issue (signs a router
# certificate with the hub certificate key, grants the /60, revokes) and hams_hub_grants (daemons/hams_net_bcast), static musl binaries
# built with the host's cargo (OpenSSL vendored) against the SDK's cross compiler, as for hams-node-linkstate (see ../ham-proxy/Makefile
# and ../hams-node/README.md for the Rust targets and RUST_BUILD_STD). Nothing here needs the internet.
include $(TOPDIR)/rules.mk

PKG_NAME:=hams-hub-operator
PKG_VERSION:=0.1.0
PKG_RELEASE:=1
PKG_LICENSE:=AGPL-3.0-or-later

include $(INCLUDE_DIR)/package.mk

HAMS_OPEN_TREE?=$(CURDIR)/../..
RUST_TARGET?=x86_64-unknown-linux-musl
RUST_BUILD_STD?=
# OPENSSL_DIR: for a target the openssl-src crate cannot build OpenSSL for (32-bit powerpc), link the SDK's OpenSSL (staging_dir/target-*/usr) instead of --features vendored.
OPENSSL_DIR?=
CARGO_CMD=cargo $(if $(RUST_BUILD_STD),+nightly)
CARGO_STD=$(if $(RUST_BUILD_STD),-Z build-std=std$(comma)panic_abort)
comma:=,
CARGO_LINKER=$(TARGET_CC_NOCACHE)

define Package/hams-hub-operator
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Hamlink hub operator tools: issue router certificates and grants offline
  URL:=https://hams.com
  DEPENDS:=+libgcc +libatomic
endef

define Package/hams-hub-operator/description
  hams_hub_issue signs a 90-day router certificate with the hub certificate key for an operator the hub vouches for, grants the operator
  a /60 from the hub's own block, and revokes a router certificate on the hub's hamlink-hub-revoked channel. hams_hub_grants edits and
  publishes the hub's grant list. Both work with no internet; publishing needs a link to a broadcast server.
endef

define Build/Prepare
	mkdir -p $(PKG_BUILD_DIR)
endef

define Build/Compile
	cd $(HAMS_OPEN_TREE)/daemons/hams_net_bcast && \
	$(if $(OPENSSL_DIR),OPENSSL_DIR=$(OPENSSL_DIR) OPENSSL_STATIC=1 RUSTFLAGS="-C link-arg=-lssp_nonshared") \
	CC_$(subst -,_,$(RUST_TARGET))="$(CARGO_LINKER)" \
	CARGO_TARGET_$(shell echo $(RUST_TARGET) | tr 'a-z-' 'A-Z_')_LINKER="$(CARGO_LINKER)" \
	$(CARGO_CMD) build --release --locked $(if $(OPENSSL_DIR),,--features vendored) --bin hams_hub_issue --bin hams_hub_grants --target $(RUST_TARGET) $(CARGO_STD) --target-dir $(PKG_BUILD_DIR)/target
endef

define Package/hams-hub-operator/install
	$(INSTALL_DIR) $(1)/usr/sbin
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/target/$(RUST_TARGET)/release/hams_hub_issue $(1)/usr/sbin/
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/target/$(RUST_TARGET)/release/hams_hub_grants $(1)/usr/sbin/
endef

$(eval $(call BuildPackage,hams-hub-operator))
