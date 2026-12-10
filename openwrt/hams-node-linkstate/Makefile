# SPDX-License-Identifier: GPL-2.0-or-later
# hams-node-linkstate: hams_node_linkstate (daemons/hams_net_bcast), the Hamlink hub's link-state router, a static musl binary built with
# the host's cargo (OpenSSL vendored) against the SDK's cross compiler, as for hams-node-hosts and ham-proxy (see ../ham-proxy/Makefile
# and ../hams-node/README.md for the Rust targets and RUST_BUILD_STD).
include $(TOPDIR)/rules.mk

PKG_NAME:=hams-node-linkstate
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

define Package/hams-node-linkstate
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Hamlink hub link-state router
  URL:=https://hams.com
  DEPENDS:=+hams-node +hams-node-ssh-none +uci +ip-tiny +libgcc +libatomic
endef

define Package/hams-node-linkstate/description
  Floods Hamlink routing files with its neighbours over UDP, computes shortest paths and installs the routes with ip route
  (protocol 201, metric 50). Reads the roots, intermediates and CRLs from the cache hams-node-ssh-none keeps with hams-ssh-fetch. Off by default; needs a callsign and at least one neighbour in /etc/config/hams_node_linkstate.
endef

define Package/hams-node-linkstate/conffiles
/etc/config/hams_node_linkstate
endef

define Build/Prepare
	mkdir -p $(PKG_BUILD_DIR)
endef

define Build/Compile
	cd $(HAMS_OPEN_TREE)/daemons/hams_net_bcast && \
	$(if $(OPENSSL_DIR),OPENSSL_DIR=$(OPENSSL_DIR) OPENSSL_STATIC=1 RUSTFLAGS="-C link-arg=-lssp_nonshared") \
	CC_$(subst -,_,$(RUST_TARGET))="$(CARGO_LINKER)" \
	CARGO_TARGET_$(shell echo $(RUST_TARGET) | tr 'a-z-' 'A-Z_')_LINKER="$(CARGO_LINKER)" \
	$(CARGO_CMD) build --release --locked $(if $(OPENSSL_DIR),,--features vendored) --bin hams_node_linkstate --target $(RUST_TARGET) $(CARGO_STD) --target-dir $(PKG_BUILD_DIR)/target
endef

define Package/hams-node-linkstate/install
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/etc/init.d $(1)/etc/config $(1)/etc/hams-node
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/target/$(RUST_TARGET)/release/hams_node_linkstate $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/etc/init.d/hams-node-linkstate $(1)/etc/init.d/
	$(INSTALL_CONF) ./files/etc/config/hams_node_linkstate $(1)/etc/config/
	$(INSTALL_DATA) ./files/etc/hams-node/hamlink-hubs $(1)/etc/hams-node/
endef

$(eval $(call BuildPackage,hams-node-linkstate))
