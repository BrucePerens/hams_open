# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-linkstate: the init script with stand-in tools writes the daemon's configuration, which the real hams_node_linkstate
accepts (it gets as far as the certificate files); the shipped hub list and config are well formed. Builds the binary with cargo."""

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
config_list_foreach() { [ -n "$NEIGHBOURS" ] && printf '%s\n' "$NEIGHBOURS" | while read -r n; do "$3" "$n"; done; }
. "$SCRIPT"
"$@"
"""


class LinkstateTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        (self.root / "bin").mkdir()
        self.uci({"enabled": "1", "me": "k6bp", "bind": "127.0.0.1:0", "metric": "50", "hubs": "/nonexistent/hubs",
                  "roots": "/r", "crls": "/c", "certs": "/x", "issuer_keys": "/k"})

    def uci(self, values):
        cases = "".join("hams_node_linkstate.main.%s) echo '%s';; " % kv for kv in values.items())
        p = self.root / "bin" / "uci"
        p.write_text('#!/bin/sh\ncase "$3" in %s esac\nexit 0\n' % cases)
        p.chmod(0o755)

    def run_fn(self, fn, neighbours="K7XYZ 192.0.2.1:7374 wg0 fe80::2"):
        conf = self.root / "linkstate.conf"
        env = dict(os.environ, PATH="%s:%s" % (self.root / "bin", os.environ["PATH"]), FAKE=str(self.root), SCRIPT=str(INITD),
                   HAMS_NODE_LINKSTATE_CONF=str(conf), HAMS_NODE_LINKSTATE_STATE=str(self.root / "state"), HAMS_NODE_LINKSTATE_BIN="/usr/sbin/hams_node_linkstate",
                   NEIGHBOURS=neighbours)
        (self.root / "log").unlink(missing_ok=True)
        r = subprocess.run(["sh", "-c", HARNESS, "sh", fn], env=env, capture_output=True, text=True, cwd=self.root)
        log = self.root / "log"
        return r, conf, log.read_text().splitlines() if log.exists() else []

    def test_start_writes_the_settings_and_runs_the_daemon_on_the_file(self):
        r, conf, log = self.run_fn("start_service")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(conf.read_text().splitlines(), [
            "me k6bp", "bind 127.0.0.1:0", "metric 50", "hubs /nonexistent/hubs", "roots /r", "crls /c", "certs /x",
            "issuer_keys /k", "neighbour K7XYZ 192.0.2.1:7374 wg0 fe80::2"])
        self.assertIn("procd_set_param command /usr/sbin/hams_node_linkstate %s" % conf, log)
        self.assertIn("procd_set_param respawn", log)

    def test_disabled_does_nothing(self):
        self.uci({"enabled": "0"})
        r, conf, log = self.run_fn("start_service")
        self.assertEqual((r.returncode, log, conf.exists()), (0, [], False))

    def test_no_callsign_or_no_neighbour_refuses(self):
        self.uci({"enabled": "1"})
        r, _, log = self.run_fn("start_service")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no callsign", r.stderr)
        self.uci({"enabled": "1", "me": "K6BP", "bind": "127.0.0.1:0", "hubs": "h", "roots": "r", "crls": "c", "certs": "x",
                  "issuer_keys": "k"})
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
        build = subprocess.run(["cargo", "build", "--bin", "hams_node_linkstate"], cwd=CRATE, capture_output=True, text=True)
        if build.returncode != 0:
            self.skipTest("cannot build the daemon: " + build.stderr[-300:])
        _, conf, _ = self.run_fn("start_service")
        target = subprocess.run(["cargo", "metadata", "--format-version=1", "--no-deps"], cwd=CRATE, capture_output=True, text=True)
        import json
        exe = pathlib.Path(json.loads(target.stdout)["target_directory"]) / "debug" / "hams_node_linkstate"
        r = subprocess.run([str(exe), str(conf)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("/nonexistent/hubs", r.stderr)  # past the configuration, stopped at the first file

    def test_makefile_builds_the_binary_with_vendored_openssl(self):
        mk = (PKG / "Makefile").read_text()
        self.assertIn("--features vendored --bin hams_node_linkstate", mk)
        self.assertIn("--locked", mk)


if __name__ == "__main__":
    unittest.main()
