# SPDX-License-Identifier: GPL-2.0-or-later
define Package/hams-node-boundary
  SECTION:=net
  CATEGORY:=Network
  TITLE:=hams.com Net Part 97 boundary (no encryption toward RF) for hams-node
  URL:=https://hams.com
  DEPENDS:=+nftables-json
  PKGARCH:=all
endef

define Package/hams-node-boundary/description
  Loads the nftables table hams_boundary at boot: encrypted services are dropped and counted toward RF, end-to-end encrypted
  traffic is marked for the tunnel-only route (hams-node-rf-route), and each new flow toward RF is logged for station identification.
endef

define Package/hams-node-boundary/postinst
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-node-boundary enable; /etc/init.d/hams-node-boundary start; }
exit 0
endef

define Package/hams-node-boundary/prerm
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-node-boundary stop; /etc/init.d/hams-node-boundary disable; }
exit 0
endef

define Package/hams-node-boundary/install
	$(INSTALL_DIR) $(1)/etc/hams-node $(1)/etc/init.d
	$(INSTALL_DATA) ./files/etc/hams-node/boundary.nft $(1)/etc/hams-node/
	$(INSTALL_BIN) ./files/etc/init.d/hams-node-boundary $(1)/etc/init.d/
endef
