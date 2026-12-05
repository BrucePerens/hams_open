# SPDX-License-Identifier: GPL-2.0-or-later
"""The none Dropbear builds, authenticates by public key and runs a command; the stock cipher names are refused. Builds once (downloads the pinned tarball on first run)."""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parents[1]
PORT = "2298"
LOOPBACK = "127.0.0.1"  # burn-ignore-self-hosted-server: the test starts this server itself, moments before, on the same loopback


class NoneDropbear(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Dropbear refuses an authorized_keys directory whose path is group/other writable, so the work dir is under $HOME, not /tmp.
        cls.base = pathlib.Path(tempfile.mkdtemp(prefix="hams-ssh-", dir=pathlib.Path.home()))
        cls.base.chmod(0o700)
        cls.bin = cls.base / "bin"
        subprocess.run([str(HERE / "build_hams_dropbear.sh"), "-o", str(cls.bin)], check=True, stdout=subprocess.DEVNULL)
        keys = cls.base / "keys"
        keys.mkdir(mode=0o700)
        cls.user_key = cls.base / "user"
        for name in ("host", "user"):
            subprocess.run([str(cls.bin / "hams-dropbearkey"), "-t", "ecdsa", "-s", "256", "-f", str(cls.base / name)], check=True, capture_output=True)
        pub = subprocess.run([str(cls.bin / "hams-dropbearkey"), "-y", "-f", str(cls.user_key)], check=True, capture_output=True, text=True).stdout
        (keys / "authorized_keys").write_text("".join(line + "\n" for line in pub.splitlines() if line.startswith("ecdsa")))
        (keys / "authorized_keys").chmod(0o600)
        cls.log = open(cls.base / "server.log", "w")
        cls.server = subprocess.Popen(
            [str(cls.bin / "hams-dropbear"), "-F", "-E", "-s", "-w", "-j", "-k", "-r", str(cls.base / "host"), "-p", LOOPBACK + ":" + PORT, "-D", str(keys)],
            stderr=cls.log, env={**os.environ, "HAMS_SSH_CALL": "W1AW"},
        )

    @classmethod
    def tearDownClass(cls):
        cls.server.terminate()
        cls.server.wait()
        cls.log.close()
        shutil.rmtree(cls.base)

    def client(self, *extra):
        return subprocess.run(
            [str(self.bin / "hams-dbclient"), "-y", "-i", str(self.user_key), "-p", PORT, *extra, os.environ.get("USER", "root") + "@" + LOOPBACK, "echo clear-ok"],
            capture_output=True, text=True, timeout=30, env={**os.environ, "HOME": str(self.base), "HAMS_SSH_CALL": "K6BP"},
        )

    def test_none_cipher_logs_in(self):
        result = self.client("-c", "none", "-m", "hmac-sha2-256")
        self.assertEqual(result.stdout.strip(), "clear-ok", result.stderr)

    def test_the_server_refuses_a_real_cipher(self):
        # The stock OpenSSH client offers real ciphers only, so the server's none-only table leaves no common cipher.
        openssh_key = self.base / "user.openssh"
        subprocess.run([str(self.bin / "hams-dropbearconvert"), "dropbear", "openssh", str(self.user_key), str(openssh_key)], check=True, capture_output=True)
        result = subprocess.run(
            ["ssh", "-F", "/dev/null", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", "-i", str(openssh_key),
             "-p", PORT, LOOPBACK, "echo clear-ok"], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("no matching cipher", result.stderr)


if __name__ == "__main__":
    unittest.main()
