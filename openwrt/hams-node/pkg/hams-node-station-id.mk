# SPDX-License-Identifier: GPL-2.0-or-later
define Package/hams-node-station-id
  SECTION:=net
  CATEGORY:=Network
  TITLE:=hams.com Net station-identification record for traffic crossing to RF
  URL:=https://hams.com
  DEPENDS:=+hams-node-enroll
  PKGARCH:=all
endef

define Package/hams-node-station-id/description
  Part 97: reads the system log for the flows the ham_boundary ruleset logs (prefix "hams-station-id ") and keeps
  one line per new flow toward RF with the time, the owner's callsign, the source and the destination.
endef

define Package/hams-node-station-id/install
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/etc/init.d
	$(INSTALL_BIN) ./files/usr/sbin/hams-node-station-id $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/etc/init.d/hams-node-station-id $(1)/etc/init.d/
endef
