# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-linkstate: the init script with stand-in tools writes the daemon's configuration, which the real hams_node_linkstate
accepts (it gets as far as the certificate files); the shipped hub list and config are well formed. Builds the binary with cargo."""

import json
import os
import pathlib
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
PKG = HERE.parent
INITD = PKG / "files" / "etc" / "init.d" / "hams-node-linkstate"
CRATE = HERE.parents[2] / "daemons" / "hams_net_bcast"
HARNESS = """
procd_open_instance() { echo procd_open_instance >> "$FAKE/log"; }
procd_close_instance() { echo procd_close_instance >> "$FAKE/log"; }
procd_set_param() { echo "procd_set_param $*" >> "$FAKE/log"; }
procd_add_reload_trigger() { :; }
config_load() { :; }
config_list_foreach() { case $2 in neighbour) l=$NEIGHBOURS;; *) l=$LINKS;; esac; [ -z "$l" ] || printf '%s\n' "$l" | while read -r n; do "$3" "$n"; done; }
. "$SCRIPT"
"$@"
"""


class LinkstateTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        (self.root / "bin").mkdir()
        self.uci({"enabled": "1", "me": "k6bp", "bind": "[::1]:0", "metric": "50", "hubs": "/nonexistent/hubs",
                  "issuer_keys": "/k"})

    def uci(self, values):
        cases = "".join("%s) echo '%s';; " % (k if "." in k else "hams_node_linkstate.main." + k, v) for k, v in values.items())
        p = self.root / "bin" / "uci"
        p.write_text('#!/bin/sh\ncase "$3" in %s esac\nexit 0\n' % cases)
        p.chmod(0o755)

    def run_fn(self, fn, neighbours="K7XYZ 192.0.2.1:7374 wg0 fe80::2", links=""):
        conf = self.root / "linkstate.conf"
        env = dict(os.environ, PATH="%s:%s" % (self.root / "bin", os.environ["PATH"]), FAKE=str(self.root), SCRIPT=str(INITD),
                   HAMS_NODE_LINKSTATE_CONF=str(conf), HAMS_NODE_LINKSTATE_STATE=str(self.root / "state"), HAMS_NODE_LINKSTATE_BIN="/usr/sbin/hams_node_linkstate",
                   NEIGHBOURS=neighbours, LINKS=links)
        (self.root / "log").unlink(missing_ok=True)
        r = subprocess.run(["sh", "-c", HARNESS, "sh", fn], env=env, capture_output=True, text=True, cwd=self.root)
        log = self.root / "log"
        return r, conf, log.read_text().splitlines() if log.exists() else []

    def test_start_writes_the_settings_and_runs_the_daemon_on_the_file(self):
        r, conf, log = self.run_fn("start_service")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(conf.read_text().splitlines(), [
            "me k6bp", "bind [::1]:0", "metric 50", "hubs /nonexistent/hubs",
            "issuer_keys /k", "roots /etc/hams-ssh/anchors.pem", "crls /etc/hams-ssh/crl.pem",
            "certs /etc/hams-ssh/intermediates.pem", "neighbour K7XYZ 192.0.2.1:7374 wg0 fe80::2"])
        self.assertIn("procd_set_param command /usr/sbin/hams_node_linkstate %s" % conf, log)
        self.assertIn("procd_set_param respawn", log)

    def test_the_publishing_settings_and_links_are_written_and_the_daemon_accepts_them(self):
        self.uci({"enabled": "1", "me": "k6bp", "hubs": "/nonexistent/hubs", "issuer_keys": "/k", "block": "2001:db8:100::/56",
                  "key": "/m.key", "chain": "/m.pem"})
        _, conf, _ = self.run_fn("start_service", links="K7XYZ tunnel 100")
        for line in ("block 2001:db8:100::/56", "key /m.key", "chain /m.pem", "link K7XYZ tunnel 100"):
            self.assertIn(line + "\n", conf.read_text())
        r = subprocess.run([self.build(), str(conf)], capture_output=True, text=True, timeout=30)
        self.assertIn("/nonexistent/hubs", r.stderr)

    def build(self):
        build = subprocess.run(["cargo", "build", "--bin", "hams_node_linkstate"], cwd=CRATE, capture_output=True, text=True)
        self.assertEqual(build.returncode, 0, build.stderr[-500:])
        target = subprocess.run(["cargo", "metadata", "--format-version=1", "--no-deps"], cwd=CRATE, capture_output=True, text=True)
        return str(pathlib.Path(json.loads(target.stdout)["target_directory"]) / "debug" / "hams_node_linkstate")

    def test_shadow_is_written_only_when_set(self):
        _, conf, _ = self.run_fn("start_service")
        self.assertNotIn("shadow", conf.read_text())
        self.uci({"enabled": "1", "me": "k6bp", "shadow": "on", "hubs": "/h", "issuer_keys": "/k"})
        _, conf, _ = self.run_fn("start_service")
        self.assertIn("shadow on\n", conf.read_text())

    def test_the_cache_paths_are_the_ones_of_hams_node_ssh_none(self):
        self.uci({"enabled": "1", "me": "K6BP", "hubs": "/h", "issuer_keys": "/k", "hams_node_ssh_none.main.anchors": "/c/a.pem"})
        _, conf, _ = self.run_fn("start_service")
        self.assertIn("roots /c/a.pem", conf.read_text())

    def test_the_package_fetches_no_certificates_and_schedules_nothing(self):
        init = (PKG / "files/etc/init.d/hams-node-linkstate").read_text()
        self.assertNotIn("hams-ssh-fetch", init.replace("hams-ssh-fetch (paths", ""))
        self.assertNotIn("crontab", init.lower())
        _, conf, _ = self.run_fn("start_service")
        self.assertNotIn("certs/", conf.read_text())
        self.assertEqual(conf.read_text().count("roots "), 1, "intermediates are never roots")

    def test_the_package_ships_no_trust_files_and_the_issuer_pin_is_in_hams_node(self):
        self.assertFalse(any(p.suffix == ".pem" or p.name == "relay_issuer_keys" for p in (PKG / "files").rglob("*")))
        pin = PKG.parent / "hams-node/files/etc/hams-node/relay_issuer_keys"
        keys = [l for l in pin.read_text().splitlines() if l and not l.startswith("#")]
        self.assertTrue(keys)
        for k in keys:
            self.assertEqual((len(k), k[:2]), (130, "04"))
            int(k, 16)
        self.assertIn("relay_issuer_keys", (PKG.parent / "hams-node/pkg/hams-node.mk").read_text())
        self.assertIn("+hams-node-ssh-none", (PKG / "Makefile").read_text())

    def test_missing_anchors_are_made_from_the_packaged_bundle_before_the_daemon_starts(self):
        # hams-node-ssh-none stops before its refresh while the node has no key yet, so anchors.pem may not exist when this service starts
        anchors = self.root / "anchors.pem"
        self.uci({"enabled": "1", "me": "K6BP", "hubs": "/h", "issuer_keys": "/k", "hams_node_ssh_none.main.anchors": str(anchors)})
        refresh = self.root / "bin" / "ssh-none"
        refresh.write_text('#!/bin/sh\necho "refresh $1" >> "$FAKE/log"; echo cert > %s\n' % anchors)
        refresh.chmod(0o755)
        os.environ["HAMS_NODE_SSH_NONE_INIT"] = str(refresh)
        self.addCleanup(os.environ.pop, "HAMS_NODE_SSH_NONE_INIT")
        _, _, log = self.run_fn("start_service")
        self.assertIn("refresh refresh", log)
        self.assertTrue(anchors.exists())
        _, _, log = self.run_fn("start_service")
        self.assertNotIn("refresh refresh", log, "present anchors are left alone")

    def test_disabled_does_nothing(self):
        self.uci({"enabled": "0"})
        r, conf, log = self.run_fn("start_service")
        self.assertEqual((r.returncode, log, conf.exists()), (0, [], False))

    def test_no_callsign_or_no_neighbour_refuses(self):
        self.uci({"enabled": "1"})
        r, _, log = self.run_fn("start_service")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no callsign", r.stderr)
        self.uci({"enabled": "1", "me": "K6BP", "bind": "[::1]:0", "hubs": "h", "issuer_keys": "k"})
        r, _, log = self.run_fn("start_service", neighbours="")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no neighbour", r.stderr)
        self.assertFalse(any(l.startswith("procd_set_param command") for l in log))

    def test_stop_removes_the_file(self):
        _, conf, _ = self.run_fn("start_service")
        self.run_fn("stop_service")
        self.assertFalse(conf.exists())

    def test_shipped_hub_list_has_the_format_line_and_the_config_is_off(self):
        self.assertEqual((PKG / "files/etc/hams-node/hamlink-hubs").read_text().splitlines()[0], "hamlink-hubs 1")
        cfg = (PKG / "files/etc/config/hams_node_linkstate").read_text()
        self.assertIn("option enabled '0'", cfg)

    def test_the_real_daemon_accepts_the_written_file(self):
        exe = self.build()
        _, conf, _ = self.run_fn("start_service")
        r = subprocess.run([exe, str(conf)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("/nonexistent/hubs", r.stderr)  # past the configuration, stopped at the first file

    def test_makefile_builds_the_binary_with_vendored_openssl(self):
        mk = (PKG / "Makefile").read_text()
        self.assertIn("$(if $(OPENSSL_DIR),,--features vendored) --bin hams_node_linkstate", mk)
        self.assertIn("OPENSSL_DIR?=", mk)  # the SDK's OpenSSL for the targets the openssl-src crate cannot build for (32-bit powerpc)
        self.assertIn("--locked", mk)


if __name__ == "__main__":
    unittest.main()
