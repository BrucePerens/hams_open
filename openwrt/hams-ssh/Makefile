# SPDX-License-Identifier: GPL-2.0-or-later
# The none Dropbear (authenticated, integrity-protected, unencrypted ssh for amateur RF; hams_shared docs/design/hams-ssh-unencrypted.md): upstream Dropbear
# plus patches/*.patch, built with localoptions.h, installed as hams-dropbear / hams-dbclient / hams-dropbearconvert beside the stock Dropbear
# and never in its place (a stock server cannot restrict the cipher a client picks). Also installs hams-ssh-certs (the check of the certificate a peer presents) and the
# hams-ssh client wrapper. The node side (init script, config, cron) is hams-node-ssh-none in ../hams-node.
include $(TOPDIR)/rules.mk

PKG_NAME:=hams-dropbear
PKG_VERSION:=2025.89
PKG_RELEASE:=1
PKG_SOURCE:=dropbear-$(PKG_VERSION).tar.bz2
PKG_SOURCE_URL:=https://matt.ucc.asn.au/dropbear/releases
PKG_HASH:=0d1f7ca711cfc336dc8a85e672cab9cfd8223a02fe2da0a4a7aeb58c9e113634
PKG_BUILD_DIR:=$(BUILD_DIR)/dropbear-$(PKG_VERSION)-hams
PKG_LICENSE:=MIT
PKG_BUILD_PARALLEL:=1

include $(INCLUDE_DIR)/package.mk

define Package/hams-dropbear
  SECTION:=net
  CATEGORY:=Network
  TITLE:=hams.com unencrypted-but-authenticated ssh (Dropbear, none cipher, own binaries)
  URL:=https://hams.com
  DEPENDS:=+openssl-util +coreutils-od +shadow-useradd   # shadow-useradd: hams-ssh-adduser (stock busybox has no adduser); hams-ssh-certs and hams-ssh-fetch use od; OpenWrt busybox has none (found in the HAM-0026 QEMU test)
endef

define Package/hams-dropbear/description
  Dropbear that offers only the none cipher (nothing encrypted, every packet carries an HMAC) with public-key login, for amateur RF.
  Installed beside the stock dropbear, which is untouched. hams-ssh-certs checks the certificate each end presents when it connects (nothing is published or cached per member).
endef

CONFIGURE_ARGS += --enable-bundled-libtom --disable-zlib --disable-pam --disable-lastlog --disable-utmp --disable-utmpx --disable-wtmp --disable-wtmpx

# The tarball unpacks as dropbear-VERSION, the same directory the stock dropbear package uses, so unpack it into this package's own build directory.
define Build/Prepare
	mkdir -p $(PKG_BUILD_DIR)
	bzcat $(DL_DIR)/$(PKG_SOURCE) | tar -C $(PKG_BUILD_DIR) --strip-components=1 -xf -
	$(Build/Patch)
endef

define Build/Configure
	cp ./localoptions.h $(PKG_BUILD_DIR)/localoptions.h
	$(call Build/Configure/Default)
endef

define Build/Compile
	$(MAKE) -C $(PKG_BUILD_DIR) PROGRAMS="dropbear dbclient dropbearkey dropbearconvert"
endef

define Package/hams-dropbear/install
	$(INSTALL_DIR) $(1)/usr/sbin $(1)/usr/bin $(1)/usr/libexec
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/dropbear $(1)/usr/sbin/hams-dropbear
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/dbclient $(1)/usr/bin/hams-dbclient
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/dropbearkey $(1)/usr/bin/hams-dropbearkey
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/dropbearconvert $(1)/usr/bin/hams-dropbearconvert
	$(INSTALL_BIN) ./hams-ssh-certs $(1)/usr/sbin/
	$(INSTALL_BIN) ./hams-ssh-fetch $(1)/usr/sbin/
	$(INSTALL_BIN) ./files/usr/bin/hams-ssh $(1)/usr/bin/
	$(INSTALL_BIN) ./files/usr/libexec/hams-ssh-adduser $(1)/usr/libexec/
endef

$(eval $(call BuildPackage,hams-dropbear))
