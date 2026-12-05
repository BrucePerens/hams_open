# SPDX-License-Identifier: GPL-2.0-or-later
define Package/hams-gateway
  SECTION:=net
  CATEGORY:=Network
  TITLE:=hams.com Net gateway: everything a router needs, one package
  URL:=https://hams.com
  DEPENDS:=+hams-node +hams-node-fw +hams-node-boundary +hams-node-dns +hams-node-enroll
  PKGARCH:=all
endef

define Package/hams-gateway/description
  Installs the hams.com Net gateway as one package (apk add hams-gateway): hams-node, the firewall zones, the Part 97
  boundary (no encryption toward RF), the .ham name forwarding and enrolment. It contains no files of its own; removing it
  and its dependencies undoes the install.
endef

define Package/hams-gateway/install
	true
endef
