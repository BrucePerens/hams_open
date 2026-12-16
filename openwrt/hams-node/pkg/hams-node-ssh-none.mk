# SPDX-License-Identifier: GPL-2.0-or-later
define Package/hams-node-ssh-none
  SECTION:=net
  CATEGORY:=Network
  TITLE:=hams.com unencrypted-but-authenticated ssh server for hams-node
  URL:=https://hams.com
  DEPENDS:=+hams-node +hams-dropbear +hams-node-crl +uci
  PKGARCH:=all
endef

define Package/hams-node-ssh-none/description
  Runs hams-dropbear (none cipher, public-key login only, one local account per callsign) on TCP 2022 of the RF interfaces' addresses. Each client presents its hams.com certificate
  when it connects (hams-ssh-certs checks it against the roots and CRL, fetched daily); nothing is published or cached per member. Separate from the stock dropbear, which stays the administration login.
endef

define Package/hams-node-ssh-none/conffiles
/etc/config/hams_node_ssh_none
endef

define Package/hams-node-ssh-none/postinst
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-node-ssh-none enable; /etc/init.d/hams-node-ssh-none start; }
exit 0
endef

define Package/hams-node-ssh-none/prerm
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-node-ssh-none stop; /etc/init.d/hams-node-ssh-none cleanup; /etc/init.d/hams-node-ssh-none disable; }
exit 0
endef

define Package/hams-node-ssh-none/install
	$(INSTALL_DIR) $(1)/etc/init.d $(1)/etc/config
	$(INSTALL_DATA) ./files/etc/hams_node_ssh_none.banner $(1)/etc/
	$(INSTALL_BIN) ./files/etc/init.d/hams-node-ssh-none $(1)/etc/init.d/
	$(INSTALL_CONF) ./files/etc/config/hams_node_ssh_none $(1)/etc/config/
endef
