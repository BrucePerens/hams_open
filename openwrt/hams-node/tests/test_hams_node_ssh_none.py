# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-ssh-none init script (sourced with procd, uci, ip and the hams-ssh tools stood in), its package files, and the hams-ssh client wrapper."""

import os
import pathlib
import subprocess
import tempfile
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "hams-ssh" / "tests"))
import test_throwaway_ca as throwaway_ca  # noqa: E402
NODE = HERE.parent
INITD = NODE / "files" / "etc" / "init.d" / "hams-node-ssh-none"
SSH = NODE.parent / "hams-ssh"
HARNESS = """
procd_open_instance() { echo "procd_open_instance" >> "$FAKE/log"; }
procd_close_instance() { echo "procd_close_instance" >> "$FAKE/log"; }
procd_set_param() { echo "procd_set_param $*" >> "$FAKE/log"; }
procd_add_reload_trigger() { echo "trigger $*" >> "$FAKE/log"; }
. "$SCRIPT"
"$@"
"""
UCI = """#!/bin/sh
[ "$1" = -q ] && shift
case $1 in
get) grep "^$2=" "$FAKE/uci" | cut -d= -f2- ;;
del_list) grep -vxF "${2%%=*}=${2#*=}" "$FAKE/uci" > "$FAKE/uci.new"; mv "$FAKE/uci.new" "$FAKE/uci" ;;
add_list) echo "${2%%=*}=${2#*=}" >> "$FAKE/uci"; echo "uci add_list $2" >> "$FAKE/log" ;;
commit) echo "uci commit $2" >> "$FAKE/log" ;;
esac
"""
IP = """#!/bin/sh
case $5 in rf0) echo "5: rf0    inet 10.20.30.1/8 brd 10.255.255.255 scope global rf0"; echo "5: rf0    inet6 fe80::1/64 scope link" ;; esac
"""
LOGGER = '#!/bin/sh\necho "$(basename $0) $*" >> "$FAKE/log"\n'
CONVERT = '#!/bin/sh\necho "$(basename $0) $*" >> "$FAKE/log"\necho key > "$4"\n'


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        for name, text in (("uci", UCI), ("ip", IP), ("hams-ssh-certs", LOGGER), ("hams-ssh-fetch", LOGGER), ("hams-dbclient", LOGGER), ("hams-dropbearconvert", CONVERT)):
            (self.bin / name).write_text(text)
            (self.bin / name).chmod(0o755)
        self.env = dict(os.environ, PATH="%s:%s" % (self.bin, os.environ["PATH"]), FAKE=str(self.root), SCRIPT=str(INITD), HAMS_SSH_STATE=str(self.root / "state"),
                        HAMS_SSH_CRONTAB=str(self.root / "crontab"))

    def log(self):
        path = self.root / "log"
        return path.read_text().splitlines() if path.exists() else []


class InitTests(Base):
    def run_fn(self, fn, **over):
        cfg = {"hams_node_ssh_none.main.enabled": "1", "hams_node_ssh_none.main.port": "2022", "hams_node_ssh_none.main.node_key": str(self.root / "node.key"),
               "hams_node_ssh_none.main.anchors": "/a.pem", "hams_node_ssh_none.main.intermediates": "/i.pem", "hams_node_ssh_none.main.crl": "/c.pem", "hams_node_ssh_none.main.attached": "K6BP", "hams_node_ssh_none.main.hub_revoked": "/hub-revoked",
               "hams_node_ssh_none.main.node_cert": "/node.pem", "hams_node_ssh_none.main.call": "W1AW", "hams_node_fw.main.rf_iface": "rf0"}
        cfg.update(over)
        (self.root / "uci").write_text("".join("%s=%s\n" % kv for kv in cfg.items() if kv[1] is not None))
        if "nokey" not in over and not (self.root / "node.key").exists():
            (self.root / "node.key").write_text("pem")
        (self.root / "log").unlink(missing_ok=True)
        return subprocess.run(["sh", "-c", HARNESS, "sh", fn], env=self.env, capture_output=True, text=True)

    def command(self):
        (line,) = [entry for entry in self.log() if entry.startswith("procd_set_param command")]
        return line.split()[2:]

    def test_listens_only_on_the_rf_interface_address_with_the_none_binary(self):
        result = self.run_fn("start_service")
        self.assertEqual(result.returncode, 0, result.stderr)
        command = self.command()
        self.assertEqual(command[0], "/usr/sbin/hams-dropbear")
        self.assertEqual([command[i + 1] for i, word in enumerate(command) if word == "-p"], ["10.20.30.1:2022"])
        self.assertNotIn("0.0.0.0", " ".join(command))
        self.assertIn("-s", command)
        self.assertIn("-w", command)
        self.assertEqual(command[command.index("-r") + 1], str(self.root / "state" / "host_key"))
        self.assertIn("procd_set_param respawn", self.log())

    def test_the_daemon_sends_the_clear_text_login_banner(self):
        self.run_fn("start_service")
        command = self.command()
        banner = NODE / "files" / "etc" / "hams_node_ssh_none.banner"
        self.assertEqual(command[command.index("-b") + 1], "/etc/hams_node_ssh_none.banner")
        self.assertIn("NOTHING in this session is encrypted", banner.read_text())
        self.assertIn("$(1)/etc/", (NODE / "pkg" / "hams-node-ssh-none.mk").read_text())

    def test_the_daemon_identifies_with_the_configured_call(self):
        self.run_fn("start_service", **{"hams_node_ssh_none.main.call": "K6CLUB"})
        self.assertTrue(any(e.startswith("procd_set_param env HAMS_SSH_CALL=K6CLUB ") for e in self.log()), self.log())

    def test_without_a_configured_call_the_node_certificate_call_is_used_and_no_call_means_no_start(self):
        cert, _ = throwaway_ca.ThrowawayCA(self.root / "ca").issue("node", callsign="N0ABC", eku="serverAuth")
        self.run_fn("start_service", **{"hams_node_ssh_none.main.call": None, "hams_node_ssh_none.main.node_cert": str(cert)})
        self.assertTrue(any(e.startswith("procd_set_param env HAMS_SSH_CALL=N0ABC ") for e in self.log()), self.log())
        result = self.run_fn("start_service", **{"hams_node_ssh_none.main.call": None, "hams_node_ssh_none.main.node_cert": "/missing"})
        self.assertNotIn("procd_open_instance", self.log())
        self.assertIn("no call sign", result.stderr)

    def test_the_server_presents_its_certificate_and_checks_each_clients_with_the_roots_and_crl(self):
        """No certificate is fetched or cached: the daemon gets the checker and the files it needs in its environment."""
        self.run_fn("start_service")
        (env,) = [entry for entry in self.log() if entry.startswith("procd_set_param env ")]
        for part in ("HAMS_SSH_CERT_FILE=/node.pem", "HAMS_SSH_CERT_CHECK=/usr/sbin/hams-ssh-certs", "HAMS_SSH_ANCHORS=/a.pem", "HAMS_SSH_INTERMEDIATES=/i.pem",
                     "HAMS_SSH_CRL=/c.pem", "HAMS_SSH_ADDUSER=/usr/libexec/hams-ssh-adduser", "HAMS_SSH_ATTACHED=K6BP",
                     "HAMS_SSH_HUB_REVOKED=/hub-revoked"):
            self.assertIn(part, env)
        self.assertFalse(any(entry.startswith("hams-ssh-certs") for entry in self.log()), "the check runs per connection, not at start")

    def test_refresh_fetches_only_the_roots_intermediates_and_crl(self):
        self.run_fn("refresh", **{"hams_node_ssh_none.main.ca_bundle": "/ca.pem", "hams_node_ssh_none.main.url": "http://www.ham", "hams_node_ssh_none.main.cert_url": "http://www.ham/a.pem"})
        self.assertEqual(self.log(), ["hams-ssh-fetch -u http://www.ham -m /ca.pem -a /a.pem -i /i.pem -r /c.pem"])

    def test_the_host_key_is_the_node_certificate_key_converted_once(self):
        self.run_fn("start_service")
        self.assertEqual(sum(entry.startswith("hams-dropbearconvert openssh dropbear") for entry in self.log()), 1)
        self.assertTrue((self.root / "state" / "host_key").exists())
        self.run_fn("start_service")
        self.assertEqual(sum(entry.startswith("hams-dropbearconvert") for entry in self.log()), 0, "an unchanged PEM is not converted again")

    def test_schedules_the_daily_refresh_once_and_opens_the_port(self):
        self.run_fn("start_service")
        self.run_fn("start_service")
        self.assertEqual((self.root / "crontab").read_text().count("hams-node-ssh-none refresh"), 1)
        self.assertIn("hams_node_fw.main.open=tcp:2022", (self.root / "uci").read_text())

    def test_cleanup_removes_the_cron_line_and_the_firewall_opening_and_the_package_runs_it_on_removal(self):
        self.run_fn("start_service")
        (self.root / "crontab").write_text("0 1 * * * other\n" + (self.root / "crontab").read_text())
        self.run_fn("cleanup")
        self.assertEqual((self.root / "crontab").read_text(), "0 1 * * * other\n")
        self.assertNotIn("tcp:2022", (self.root / "uci").read_text())
        self.assertIn("ssh-none cleanup", (NODE / "pkg" / "hams-node-ssh-none.mk").read_text())

    def test_disabled_no_rf_address_or_no_node_key_starts_nothing(self):
        for over in ({"hams_node_ssh_none.main.enabled": "0"}, {"hams_node_fw.main.rf_iface": "eth9"}, {"nokey": 1, "hams_node_ssh_none.main.node_key": "/missing"}):
            result = self.run_fn("start_service", **over)
            self.assertNotIn("procd_open_instance", self.log(), over)
            self.assertIn(result.returncode, (0, 1))

    def test_reload_trigger_is_the_config(self):
        self.run_fn("service_triggers")
        self.assertEqual(self.log(), ["trigger hams_node_ssh_none"])


class PackageFiles(unittest.TestCase):
    def test_the_none_binaries_are_installed_under_their_own_names_never_as_dropbear(self):
        text = (SSH / "Makefile").read_text()
        for dest in ("/usr/sbin/hams-dropbear", "/usr/bin/hams-dbclient", "/usr/bin/hams-dropbearconvert"):
            self.assertIn(dest, text)
        for stock in ("/usr/sbin/dropbear\n", "/usr/bin/dbclient\n", "/usr/sbin/dropbear "):
            self.assertNotIn(stock, text)

    def test_the_node_package_depends_on_the_none_dropbear_and_ships_init_and_config(self):
        text = (NODE / "pkg" / "hams-node-ssh-none.mk").read_text()
        self.assertIn("+hams-dropbear", text)
        self.assertIn("/etc/init.d/hams-node-ssh-none", text)
        self.assertIn("/etc/config/hams_node_ssh_none", text)
        self.assertTrue((NODE / "files" / "etc" / "config" / "hams_node_ssh_none").is_file())


class ClientWrapper(Base):
    def run_wrapper(self, *args):
        env = dict(self.env, HAMS_SSH_DIR=str(self.root / "cfg"), HOME=str(self.root / "realhome"))
        (self.root / "log").unlink(missing_ok=True)
        return subprocess.run(["sh", str(SSH / "files" / "usr" / "bin" / "hams-ssh"), *args], env=env, capture_output=True, text=True)

    def cert(self, callsign):
        cfg = self.root / "cfg"
        cfg.mkdir(exist_ok=True)
        cert, _ = throwaway_ca.ThrowawayCA(self.root / "ca").issue("member", callsign=callsign)
        (cfg / "cert.pem").write_bytes(cert.read_bytes())

    def test_the_client_identifies_with_the_call_of_its_own_certificate_and_refuses_without_one(self):
        (self.bin / "hams-dbclient").write_text('#!/bin/sh\necho "call=$HAMS_SSH_CALL" >> "$FAKE/log"\n')
        result = self.run_wrapper("w1aw@node.ham")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.log(), [])
        self.cert("K6BP")
        self.run_wrapper("w1aw@node.ham")
        self.assertEqual(self.log(), ["call=K6BP"])

    def test_connect_uses_the_cert_key_port_2022_and_batch_mode(self):
        self.cert("K6BP")
        self.run_wrapper("w1aw@node.ham", "uptime")
        (line,) = self.log()
        self.assertEqual(line, "hams-dbclient -o BatchMode=yes -i %s -p 2022 w1aw@node.ham uptime" % (self.root / "cfg" / "key"))
        self.assertNotIn(" -y", line)

    def test_refresh_fetches_the_roots_and_crl_only(self):
        self.run_wrapper("refresh")
        cfg = self.root / "cfg"
        self.assertEqual(self.log(), ["hams-ssh-fetch -m %s/member-ca.pem -a %s/anchors.pem -i %s/intermediates.pem -r %s/crl.pem" % ((cfg,) * 4)])

    def test_the_client_presents_its_certificate_and_names_the_checker(self):
        (self.bin / "hams-dbclient").write_text('#!/bin/sh\nenv | grep ^HAMS_SSH_ | sort >> "$FAKE/log"\n')
        self.cert("K6BP")
        self.run_wrapper("w1aw@node.ham")
        cfg = self.root / "cfg"
        log = self.log()
        self.assertIn("HAMS_SSH_CERT_FILE=%s/cert.pem" % cfg, log)
        self.assertIn("HAMS_SSH_ANCHORS=%s/anchors.pem" % cfg, log)
        self.assertIn("HAMS_SSH_CRL=%s/crl.pem" % cfg, log)
        self.assertTrue(any(e.startswith("HAMS_SSH_CERT_CHECK=") and e.endswith("hams-ssh-certs") for e in log), log)


if __name__ == "__main__":
    unittest.main()
