# SPDX-License-Identifier: GPL-2.0-or-later
# hams-node-crl: hams_node_crl (daemons/hams_net_bcast), the node's subscriber of the CRL broadcast channels, a static musl binary built with
# the host's cargo against the SDK's cross compiler, as for hams-node-linkstate (it needs no OpenSSL).
include $(TOPDIR)/rules.mk

PKG_NAME:=hams-node-crl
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

define Package/hams-node-crl
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Receives the certificate revocation lists by reliable broadcast
  URL:=https://hams.com
  DEPENDS:=+hams-node +uci +libgcc +libatomic
endef

define Package/hams-node-crl/description
  Subscribes to www.ham's CRL broadcast channels and writes the lists hams-node-ssh-none checks certificates against; the daily HTTP
  download stays as the catch-up. Runs while hams-node-ssh-none is enabled.
endef

define Package/hams-node-crl/postinst
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-node-crl enable; /etc/init.d/hams-node-crl start; }
exit 0
endef

define Package/hams-node-crl/prerm
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-node-crl stop; /etc/init.d/hams-node-crl disable; }
exit 0
endef

define Build/Prepare
	mkdir -p $(PKG_BUILD_DIR)
endef

define Build/Compile
	cd $(HAMS_OPEN_TREE)/daemons/hams_net_bcast && \
	CC_$(subst -,_,$(RUST_TARGET))="$(CARGO_LINKER)" \
	CARGO_TARGET_$(shell echo $(RUST_TARGET) | tr 'a-z-' 'A-Z_')_LINKER="$(CARGO_LINKER)" \
	$(CARGO_CMD) build --release --locked --no-default-features --bin hams_node_crl --target $(RUST_TARGET) $(CARGO_STD) --target-dir $(PKG_BUILD_DIR)/target
endef

define Package/hams-node-crl/install
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/etc/init.d
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/target/$(RUST_TARGET)/release/hams_node_crl $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/etc/init.d/hams-node-crl $(1)/etc/init.d/
endef

$(eval $(call BuildPackage,hams-node-crl))
