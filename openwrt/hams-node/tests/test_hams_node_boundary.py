# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for the node's Part 97 boundary loader: the shipped ruleset is what ham_boundary renders for this image (syslog log backend, as the
image has no nfnetlink_log), and the init script replaces the table with it at boot and removes it on stop."""

import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
FILES = HERE.parent / "files"
RULES = FILES / "etc" / "hams-node" / "boundary.nft"
INIT = FILES / "etc" / "init.d" / "hams-node-boundary"
sys.path.insert(0, str(HERE.parents[2] / "ham_tls"))
import ham_boundary  # noqa: E402


class BoundaryLoaderTests(unittest.TestCase):
    def run_fn(self, fn, **extra):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "bin").mkdir()
        nft = root / "bin" / "nft"
        nft.write_text('#!/bin/sh\necho "nft $*" >> "%s/log"\n[ -n "${NFT_FAIL:-}" ] && exit 1\nexit 0\n' % root)
        nft.chmod(0o755)
        uci = root / "bin" / "uci"
        uci.write_text('#!/bin/sh\ncase "$*" in *prefix60*) echo "${HAMS_TEST_P60:-}" ;; *) echo "${HAMS_TEST_RF:-}" ;; esac\n')
        uci.chmod(0o755)
        env = dict(os.environ, PATH="%s:%s" % (root / "bin", os.environ["PATH"]), HAMS_NODE_BOUNDARY_RULES=str(RULES), **extra)
        result = subprocess.run(["sh", "-c", '. "%s"; %s' % (INIT, fn)], env=env, capture_output=True, text=True)
        log = root / "log"
        return result, log.read_text().splitlines() if log.exists() else []

    def test_the_shipped_ruleset_is_the_rendered_one_for_the_syslog_backend(self):
        self.assertEqual(RULES.read_text(), ham_boundary.render_ruleset({"log_backend": "syslog"}))

    def test_the_ruleset_logs_new_flows_toward_rf_and_drops_encryption(self):
        text = RULES.read_text()
        self.assertIn('log prefix "hams-station-id "', text)
        self.assertNotIn("log group", text)
        self.assertIn("refused_encrypted", text)

    def test_start_replaces_the_table_and_loads_the_file(self):
        result, log = self.run_fn("start")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log, ["nft delete table inet hams_boundary", "nft -f %s" % RULES])

    def test_start_adds_every_known_radio_to_the_rf_interface_set(self):
        result, log = self.run_fn("start", HAMS_TEST_RF="wlan0-mesh wlan1-mesh")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            log[2:],
            [
                'nft add element inet hams_boundary rf_ifaces { "wlan0-mesh" }',
                'nft add element inet hams_inspect rf_ifaces { "wlan0-mesh" }',
                'nft add element inet hams_boundary rf_ifaces { "wlan1-mesh" }',
                'nft add element inet hams_inspect rf_ifaces { "wlan1-mesh" }',
            ],
        )

    def test_the_boundary_and_inspector_sets_of_rf_interfaces_always_get_the_same_radios(self):
        # HAM-0023: the inspector reads only flows on the radios the boundary guards; a radio in one set and not the other is a flow unseen
        result, log = self.run_fn("start", HAMS_TEST_RF="a0 b0 c0")
        self.assertEqual(result.returncode, 0, result.stderr)
        adds = {}
        for line in log:
            m = re.match(r"nft add element inet (hams_\w+) rf_ifaces \{ \"(\S+)\" \}", line)
            if m:
                adds.setdefault(m.group(1), []).append(m.group(2))
        self.assertEqual(adds["hams_boundary"], ["a0", "b0", "c0"])
        self.assertEqual(adds["hams_inspect"], adds["hams_boundary"])

    def test_both_shipped_tables_declare_the_set_the_same_way(self):
        inspect = (HERE.parents[2] / "daemons" / "hams_flow_inspect" / "hams_inspect.nft").read_text()
        decl = re.compile(r"set rf_ifaces \{\s*type ifname;")
        self.assertRegex(inspect, decl)
        self.assertRegex(RULES.read_text(), decl)

    def test_start_adds_the_nodes_prefix_to_the_set_held_to_the_allow_list(self):
        result, log = self.run_fn("start", HAMS_TEST_P60="2001:db8:ab40:10::/60")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log[2:], ["nft add element inet hams_boundary ham_src { 2001:db8:ab40:10::/60 }"])

    def test_a_failed_load_fails_the_start(self):
        result, _ = self.run_fn("start", NFT_FAIL="1")
        self.assertNotEqual(result.returncode, 0)

    def test_stop_removes_the_table(self):
        result, log = self.run_fn("stop")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log, ["nft delete table inet hams_boundary"])

    def test_the_package_ships_the_rules_and_the_init_script(self):
        mk = (HERE.parent / "pkg" / "hams-node-boundary.mk").read_text()
        self.assertIn("boundary.nft", mk)
        self.assertIn("init.d/hams-node-boundary", mk)
        self.assertIn("postinst", mk)

    def test_the_firewall_package_pulls_the_boundary_in(self):
        # hams-node-fw is the registry of RF interfaces and adds each radio to this table's set; installing it without the table
        # left the hamrf zone with no encrypted-traffic drop, allow-list or station-ID log toward RF
        mk = (HERE.parent / "pkg" / "hams-node-fw.mk").read_text()
        depends = [line for line in mk.splitlines() if line.strip().startswith("DEPENDS:=")]
        self.assertEqual(len(depends), 1)
        self.assertIn("+hams-node-boundary", depends[0].split())


if __name__ == "__main__":
    unittest.main()
