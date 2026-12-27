# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-crl: the init script (sourced with procd and uci stood in) and the package files."""

import pathlib
import subprocess
import tempfile
import unittest

PKG = pathlib.Path(__file__).resolve().parent.parent
INITD = PKG / "files" / "etc" / "init.d" / "hams-node-crl"
HARNESS = """
procd_open_instance() { :; }
procd_close_instance() { :; }
procd_set_param() { [ "$1" = command ] && { shift; printf '%s|' "$@"; echo; }; return 0; }
procd_add_reload_trigger() { :; }
uci() { case "$3" in *.enabled) echo "$ENABLED" ;; *.crl) echo /etc/hams-ssh/crl.pem ;; *.upstream) echo "$UPSTREAM" ;; esac; }
. "$SCRIPT"
start_service
"""


class NodeCrlTests(unittest.TestCase):
    def start(self, enabled="1", upstream="", owner="k6bp\n"):
        with tempfile.TemporaryDirectory() as tmp:
            (pathlib.Path(tmp) / "owner").write_text(owner)
            done = subprocess.run(["sh", "-c", HARNESS], cwd=tmp, capture_output=True, text=True, check=True,
                                  env={"PATH": "/usr/bin:/bin", "SCRIPT": str(INITD), "ENABLED": enabled, "UPSTREAM": upstream,
                                       "HAMS_NODE_OWNER": str(pathlib.Path(tmp) / "owner")})
        return done.stdout

    def test_the_program_gets_the_ssh_servers_crl_file_the_pinned_keys_and_the_download_fallback(self):
        self.assertEqual(self.start(), "/usr/sbin/hams_node_crl|--call|K6BP|--crl|/etc/hams-ssh/crl.pem|--keys|/etc/hams-node/relay_issuer_keys|--fetch|"
                                       "/etc/init.d/hams-node-ssh-none refresh|\n")
        self.assertTrue(self.start(upstream="[fd00::1]:8444").endswith("|--upstream|[fd00::1]:8444|\n"))

    def test_nothing_runs_while_the_ssh_server_is_off(self):
        self.assertEqual(self.start(enabled="0"), "")

    def test_nothing_runs_without_an_owner_callsign(self):
        for owner in ("", "not a call\n"):
            self.assertEqual(self.start(owner=owner), "")

    def test_the_ssh_package_depends_on_this_one_and_the_binary_is_installed(self):
        ssh = (PKG.parent / "hams-node" / "pkg" / "hams-node-ssh-none.mk").read_text()
        self.assertIn("+hams-node-crl", ssh)
        makefile = (PKG / "Makefile").read_text()
        self.assertIn("--bin hams_node_crl", makefile)
        self.assertIn("release/hams_node_crl $(1)/usr/sbin/", makefile)


if __name__ == "__main__":
    unittest.main()
