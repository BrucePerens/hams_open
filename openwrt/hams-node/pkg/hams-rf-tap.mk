# SPDX-License-Identifier: GPL-2.0-or-later
# Architecture dependent: carries the static hams_rf_tap binary built by daemons/hams_rf_tap/tools/cross_build.sh
# (HAMS_RF_TAP_DIST=<dir with <rust-target>/hams_rf_tap>), picked by the SDK's ARCH as for hams-flow-inspect.
HRT_TRIPLE:=$(if $(filter mipsel,$(ARCH)),mipsel-unknown-linux-musl,$(if $(filter mips,$(ARCH)),mips-unknown-linux-musl,$(if $(filter arm,$(ARCH)),armv7-unknown-linux-musleabihf,$(ARCH)-unknown-linux-musl)))

define Package/hams-rf-tap
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Hamlink RF tap: public copy of the radio traffic (HAM-0031)
  URL:=https://hams.com
  DEPENDS:=+hams-node
endef

define Package/hams-rf-tap/description
  Copies every IP packet on the node's radio interfaces to public collectors over the wired internet. What is sent or
  received by radio is public and recorded; never send a secret (a login or a bearer token) over the radio.
endef

define Package/hams-rf-tap/conffiles
/etc/config/hams_node_rf_tap
endef

define Package/hams-rf-tap/postinst
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-rf-tap enable; /etc/init.d/hams-rf-tap start; }
exit 0
endef

define Package/hams-rf-tap/prerm
#!/bin/sh
[ -n "$$IPKG_INSTROOT" ] || { /etc/init.d/hams-rf-tap stop; /etc/init.d/hams-rf-tap disable; }
exit 0
endef

define Package/hams-rf-tap/install
	test -f "$(HAMS_RF_TAP_DIST)/$(HRT_TRIPLE)/hams_rf_tap" || { echo "hams-rf-tap: no binary at HAMS_RF_TAP_DIST/$(HRT_TRIPLE)/hams_rf_tap (run daemons/hams_rf_tap/tools/cross_build.sh)" >&2; exit 1; }
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/etc/init.d $(1)/etc/config
	$(INSTALL_BIN) "$(HAMS_RF_TAP_DIST)/$(HRT_TRIPLE)/hams_rf_tap" $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/etc/init.d/hams-rf-tap $(1)/etc/init.d/
	$(INSTALL_CONF) ./files/etc/config/hams_node_rf_tap $(1)/etc/config/
endef
