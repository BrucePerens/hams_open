# SPDX-License-Identifier: GPL-2.0-or-later
"""Removing hams-node-dns takes back the dnsmasq uci options its init script added (found on a clean QEMU image: wrt.sh undo left them)."""

import pathlib
import re
import subprocess
import tempfile
import unittest

PKG = pathlib.Path(__file__).resolve().parent.parent / "pkg"
INITD = pathlib.Path(__file__).resolve().parent.parent / "files/etc/init.d/hams-node-dns"
# the conf-dir the init script sets when none is configured: the directory of its default snippet path
CONFDIR = re.search(r"OUT=\$\{HAMS_NODE_DNS_OUT:-([^}]*)/[^/}]*\}", INITD.read_text()).group(1)


def prerm():
    text = (PKG / "hams-node-dns.mk").read_text()
    return re.search(r"^define Package/hams-node-dns/prerm\n(.*?)^endef", text, re.S | re.M).group(1).replace("$$", "$")


class DnsPrerm(unittest.TestCase):
    def run_prerm(self, confdir, arg="remove"):
        with tempfile.TemporaryDirectory() as tmp:
            log = pathlib.Path(tmp) / "log"
            uci = pathlib.Path(tmp) / "uci"
            uci.write_text('#!/bin/sh\necho "$*" >> %s\n[ "$1 $2" = "-q get" ] && case "$3" in *confdir*) echo %s ;; esac\nexit 0\n' % (log, confdir))
            uci.chmod(0o755)
            subprocess.run(["sh", "-c", prerm(), "prerm", arg], check=True, env={"PATH": "%s:/usr/bin:/bin" % tmp})
            return log.read_text() if log.exists() else ""

    def test_remove_deletes_the_options_it_added(self):
        log = self.run_prerm(CONFDIR)
        self.assertIn("del_list dhcp.@dnsmasq[0].rebind_domain=ham", log)
        self.assertIn("delete dhcp.@dnsmasq[0].confdir", log)
        self.assertIn("commit dhcp", log)

    def test_a_confdir_set_by_the_owner_is_kept(self):
        self.assertNotIn("delete dhcp.@dnsmasq[0].confdir", self.run_prerm("/etc/dnsmasq.d"))

    def test_upgrade_changes_nothing(self):
        self.assertEqual(self.run_prerm(CONFDIR, "upgrade"), "")


if __name__ == "__main__":
    unittest.main()
