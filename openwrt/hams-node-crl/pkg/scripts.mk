# SPDX-License-Identifier: GPL-2.0-or-later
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
