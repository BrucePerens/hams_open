# SPDX-License-Identifier: GPL-2.0-or-later
# The one architecture-dependent subpackage: it carries the static hams_flow_inspect binary built by daemons/hams_flow_inspect/tools/cross_build.sh
# (HAMS_FLOW_INSPECT_DIST=<dir with <rust-target>/hams_flow_inspect>, see README.md), picked by the SDK's ARCH.
HFI_TRIPLE:=$(if $(filter mipsel,$(ARCH)),mipsel-unknown-linux-musl,$(if $(filter mips,$(ARCH)),mips-unknown-linux-musl,$(if $(filter arm,$(ARCH)),armv7-unknown-linux-musleabihf,$(ARCH)-unknown-linux-musl)))

define Package/hams-flow-inspect
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Hamlink RF packet inspector (HAM-0023)
  URL:=https://hams.com
  DEPENDS:=+hams-node-boundary +nftables-json +kmod-nfnetlink-queue +kmod-nft-queue
endef

define Package/hams-flow-inspect/description
  Reads the start of each flow toward RF from nftables NFQUEUE and drops what is not RFC 9150 TLS, ssh with cipher none, or plain
  HTTP/DNS. Started before the boundary table; every radio hams-node-fw knows is in both tables' sets of RF interfaces.
endef

define Package/hams-flow-inspect/postinst
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-flow-inspect enable; /etc/init.d/hams-flow-inspect start; }
exit 0
endef

define Package/hams-flow-inspect/prerm
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-flow-inspect stop; /etc/init.d/hams-flow-inspect disable; }
exit 0
endef

define Package/hams-flow-inspect/install
	test -f "$(HAMS_FLOW_INSPECT_DIST)/$(HFI_TRIPLE)/hams_flow_inspect" || { echo "hams-flow-inspect: no binary at HAMS_FLOW_INSPECT_DIST/$(HFI_TRIPLE)/hams_flow_inspect (run daemons/hams_flow_inspect/tools/cross_build.sh)" >&2; exit 1; }
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/etc/init.d $(1)/etc/hams-flow-inspect
	$(INSTALL_BIN) "$(HAMS_FLOW_INSPECT_DIST)/$(HFI_TRIPLE)/hams_flow_inspect" $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/etc/init.d/hams-flow-inspect $(1)/etc/init.d/
	$(INSTALL_DATA) ./files/etc/hams-flow-inspect/hams_inspect.nft $(1)/etc/hams-flow-inspect/
endef
