# SPDX-License-Identifier: GPL-2.0-or-later
# hams-node-hosts for the stock AREDN image of one target: hams_node_hosts (daemons/hams_net_bcast), the static musl binary built with
# the host's cargo against the SDK's cross compiler, as for ham-proxy (see ../ham-proxy/Makefile and ../hams-node/README.md for the
# Rust targets and RUST_BUILD_STD).
include $(TOPDIR)/rules.mk

PKG_NAME:=hams-node-hosts
PKG_VERSION:=0.1.0
PKG_RELEASE:=1
PKG_LICENSE:=AGPL-3.0-or-later

include $(INCLUDE_DIR)/package.mk

HAMS_OPEN_TREE?=$(CURDIR)/../..
RUST_TARGET?=x86_64-unknown-linux-musl
RUST_BUILD_STD?=
CARGO_CMD=cargo $(if $(RUST_BUILD_STD),+nightly)
CARGO_STD=$(if $(RUST_BUILD_STD),-Z build-std=std$(comma)panic_abort)
comma:=,
CARGO_LINKER=$(TARGET_CC_NOCACHE)

define Package/hams-node-hosts
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Hamlink host tables as a hosts file for dnsmasq, nearest first
  URL:=https://hams.com
  DEPENDS:=+hams-node +uci +libgcc
endef

define Package/hams-node-hosts/description
  Keeps the broadcast .ham host tables compressed on flash, renders them into one hosts file that dnsmasq reads, ordered nearest first
  from Babel (AREDN) or the kernel routes, and reloads dnsmasq at most once a minute.
endef

define Package/hams-node-hosts/conffiles
/etc/config/hams_node_hosts
endef

define Build/Prepare
	mkdir -p $(PKG_BUILD_DIR)
endef

define Build/Compile
	cd $(HAMS_OPEN_TREE)/daemons/hams_net_bcast && \
	CC_$(subst -,_,$(RUST_TARGET))="$(CARGO_LINKER)" \
	CARGO_TARGET_$(shell echo $(RUST_TARGET) | tr 'a-z-' 'A-Z_')_LINKER="$(CARGO_LINKER)" \
	$(CARGO_CMD) build --release --locked --no-default-features --bin hams_node_hosts --target $(RUST_TARGET) $(CARGO_STD) --target-dir $(PKG_BUILD_DIR)/target
endef

define Package/hams-node-hosts/install
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/etc/init.d $(1)/etc/config
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/target/$(RUST_TARGET)/release/hams_node_hosts $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/etc/init.d/hams-node-hosts $(1)/etc/init.d/
	$(INSTALL_CONF) ./files/etc/config/hams_node_hosts $(1)/etc/config/
endef

$(eval $(call BuildPackage,hams-node-hosts))
