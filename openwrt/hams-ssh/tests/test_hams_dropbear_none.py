# SPDX-License-Identifier: GPL-2.0-or-later
"""The none Dropbear builds, authenticates by public key and runs a command; the stock cipher names are refused. Builds once (downloads the pinned tarball on first run).
The certificate check is a stub here (the real one is tested in test_hams_ssh_certs.py and test_hams_ssh_e2e.py): this proves what Dropbear hands it and that it decides."""

import hashlib
import os
import pathlib
import re
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parents[1]
LOOPBACK = "127.0.0.1"  # burn-ignore-self-hosted-server: the test starts this server itself, moments before, on the same loopback
# pytest-xdist workers each run setUpClass, so each needs its own server port: with a shared one, one worker's tearDownClass stopped the other's server
with socket.socket() as _probe:
    _probe.bind((LOOPBACK, 0))
    PORT = str(_probe.getsockname()[1])


def kexinit_without_strict_kex():
    """An SSH_MSG_KEXINIT (RFC 4253 7.1) that offers a working none-cipher suite but not the strict key exchange marker (kex-strict-*-v00@openssh.com)."""
    def names(*items):
        data = ",".join(items).encode()
        return struct.pack(">I", len(data)) + data
    payload = bytes([20]) + b"\x01" * 16 + b"".join(
        names(*lst) for lst in (
            ["curve25519-sha256"], ["ecdsa-sha2-nistp256"], ["none"], ["none"], ["hmac-sha2-256"], ["hmac-sha2-256"], ["none"], ["none"], [], [])
    ) + b"\x00" + struct.pack(">I", 0)
    pad = 8 - (5 + len(payload)) % 8
    pad += 8 if pad < 4 else 0
    return struct.pack(">IB", 1 + len(payload) + pad, pad) + payload + b"\x00" * pad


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
        (keys / "authorized_keys").write_text("".join(line + "\n" for line in pub.splitlines() if line.startswith("ecdsa")))  # not read by the none build
        (keys / "authorized_keys").chmod(0o600)
        # each end presents this text; the stub records what it was run with and the chain it received, and accepts unless the file `refuse` exists
        cls.pem = "-----BEGIN CERTIFICATE-----\nAAAAAAAA\n-----END CERTIFICATE-----\n"
        (cls.base / "cert.pem").write_text(cls.pem)
        cls.stub = cls.base / "check"
        cls.stub.write_text(f'#!/bin/sh\necho "$*" >> {cls.base}/calls.$2\ncat > {cls.base}/stdin.$2\n[ ! -e {cls.base}/refuse ]\n')
        cls.stub.chmod(0o755)
        cls.log = open(cls.base / "server.log", "w")
        cls.server = subprocess.Popen(
            [str(cls.bin / "hams-dropbear"), "-F", "-E", "-s", "-w", "-j", "-k", "-r", str(cls.base / "host"), "-p", LOOPBACK + ":" + PORT, "-D", str(keys)],
            stderr=cls.log, env={**os.environ, "HAMS_SSH_CALL": "W1AW", "HAMS_SSH_CERT_FILE": str(cls.base / "cert.pem"), "HAMS_SSH_CERT_CHECK": str(cls.stub)},
        )
        deadline = time.monotonic() + 30
        while True:  # Popen returns before the server listens
            try:
                socket.create_connection((LOOPBACK, int(PORT)), timeout=1).close()
                return
            except ConnectionRefusedError:
                if cls.server.poll() is not None or time.monotonic() > deadline:
                    raise
                time.sleep(0.05)

    @classmethod
    def tearDownClass(cls):
        cls.server.terminate()
        cls.server.wait()
        cls.log.close()
        shutil.rmtree(cls.base)

    client_env = {"HAMS_SSH_CERT_CHECK": ""}

    def setUp(self):
        for f in self.base.glob("calls.*"):
            f.unlink()
        (self.base / "refuse").unlink(missing_ok=True)
        type(self).client_env = {"HAMS_SSH_CERT_CHECK": str(self.stub)}

    def client(self, *extra):
        return subprocess.run(
            [str(self.bin / "hams-dbclient"), "-i", str(self.user_key), "-p", PORT, *extra, os.environ.get("USER", "root") + "@" + LOOPBACK, "echo clear-ok"],
            capture_output=True, text=True, timeout=30, env={**os.environ, "HOME": str(self.base), "HAMS_SSH_CALL": "K6BP", "HAMS_SSH_CERT_FILE": str(self.base / "cert.pem"), **self.client_env},
        )

    def test_none_cipher_logs_in(self):
        result = self.client("-c", "none", "-m", "hmac-sha2-256")
        self.assertEqual(result.stdout.strip(), "clear-ok", result.stderr)

    def test_each_end_runs_the_checker_on_the_chain_the_other_presented(self):
        user = os.environ.get("USER", "root")
        self.assertEqual(self.client("-c", "none", "-m", "hmac-sha2-256").stdout.strip(), "clear-ok")
        server_calls = (self.base / "calls.server").read_text().splitlines()
        # first with the login name only (the account of a never-before-seen member can be made), then with the offered key
        self.assertEqual(server_calls[0], f"peer server {user}")
        self.assertRegex(server_calls[-1], rf"^peer server {user} ecdsa-sha2-nistp256 00000013[0-9a-f]+$")
        self.assertEqual((self.base / "stdin.server").read_text(), self.pem)
        (client_call,) = (self.base / "calls.client").read_text().splitlines()
        self.assertRegex(client_call, rf"^peer client {re.escape(LOOPBACK)} ecdsa-sha2-nistp256 00000013[0-9a-f]+$")
        self.assertEqual((self.base / "stdin.client").read_text(), self.pem)

    def test_a_refusing_checker_means_no_login_and_no_checker_means_no_trust(self):
        (self.base / "refuse").write_text("")
        result = self.client("-c", "none", "-m", "hmac-sha2-256")
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("clear-ok", result.stdout)
        (self.base / "refuse").unlink()
        type(self).client_env = {"HAMS_SSH_CERT_CHECK": ""}
        result = self.client("-c", "none", "-m", "hmac-sha2-256")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("validate host key", result.stderr)

    # Hostile peers: what a stranger sends before the SSH version string (the in-band certificate lines). Bounded by the server's own limits: it must stay up,
    # keep serving, hand the checker at most HAMS_CERT_MAX (8192) bytes and never let a connection that sends too much (or too slowly) hold a login.
    def raw(self, chunks, pause=0.0, read_for=5.0):
        """Connect, send each chunk, return what the server sent back (until it closes, or read_for seconds)."""
        got = b""
        with socket.create_connection((LOOPBACK, int(PORT)), timeout=10) as sock:
            sock.settimeout(0.2)
            try:
                for chunk in chunks:
                    sock.sendall(chunk)
                    if pause:
                        time.sleep(pause)
            except OSError:
                got = b""  # the server hung up on us, as it should
            end = time.monotonic() + read_for
            while time.monotonic() < end:
                try:
                    data = sock.recv(65536)
                except OSError:  # timeout: nothing yet
                    continue
                if not data:
                    break
                got += data
        return got

    def still_serves(self):
        self.assertEqual(self.client("-c", "none", "-m", "hmac-sha2-256").stdout.strip(), "clear-ok")

    def test_hostile_pre_version_data_neither_crashes_hangs_nor_reaches_the_checker_oversized(self):
        pem_line = b"A" * 64 + b"\n"
        cases = {
            "more than 100 lines": [b"-----BEGIN CERTIFICATE-----\n" + pem_line * 300],
            "10 MB with no newline": [b"B" * 65536] * 160,
            "lines over 255 bytes": [(b"C" * 300 + b"\n") * 60],
            "NULs and CRs": [b"\0\r\n\r\r\n\0\0" * 500 + b"\n"],
            "chain then no version": [b"-----BEGIN CERTIFICATE-----\n" + pem_line * 50 + b"-----END CERTIFICATE-----\n"],
        }
        for label, chunks in cases.items():
            with self.subTest(label):
                self.raw(chunks, read_for=3.0)
                self.still_serves()
        for f in self.base.glob("stdin.*"):
            self.assertLessEqual(f.stat().st_size, 8192, f.name)

    def test_a_peer_that_sends_a_valid_version_after_a_lot_of_chain_gets_at_most_the_cap_to_the_checker(self):
        pem_line = b"D" * 64 + b"\n"
        (self.base / "stdin.server").unlink(missing_ok=True)
        self.raw([b"-----BEGIN CERTIFICATE-----\n" + pem_line * 90 + b"SSH-2.0-hostile\r\n"], read_for=3.0)
        self.still_serves()
        for f in self.base.glob("stdin.*"):
            self.assertLessEqual(f.stat().st_size, 8192, f.name)

    def test_a_slow_drip_peer_does_not_stop_other_logins(self):
        drip = threading.Thread(target=self.raw, args=([b"-----BEGIN CERTIFICATE-----\n"] + [b"E"] * 40,), kwargs={"pause": 0.1, "read_for": 6.0})
        drip.start()
        try:
            self.still_serves()
        finally:
            drip.join()
        self.still_serves()

    def test_the_server_refuses_a_real_cipher(self):
        # The stock OpenSSH client offers real ciphers only, so the server's none-only table leaves no common cipher.
        openssh_key = self.base / "user.openssh"
        subprocess.run([str(self.bin / "hams-dropbearconvert"), "dropbear", "openssh", str(self.user_key), str(openssh_key)], check=True, capture_output=True)
        result = subprocess.run(
            ["ssh", "-F", "/dev/null", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "BatchMode=yes", "-i", str(openssh_key),
             "-p", PORT, LOOPBACK, "echo clear-ok"], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("no matching cipher", result.stderr)

    def test_the_server_refuses_a_peer_without_strict_key_exchange(self):
        # Terrapin: with nothing encrypted, a peer that does not offer kex-strict is refused, and the server keeps serving.
        self.raw([b"SSH-2.0-nostrict\r\n", kexinit_without_strict_kex()], read_for=2.0)
        time.sleep(0.3)
        self.assertIn("does not offer strict key exchange", (self.base / "server.log").read_text())
        self.still_serves()

    def test_the_client_refuses_a_server_without_strict_key_exchange(self):
        with socket.socket() as listener:
            listener.bind((LOOPBACK, 0))
            listener.listen(1)
            port = listener.getsockname()[1]
            client = subprocess.Popen(
                [str(self.bin / "hams-dbclient"), "-i", str(self.user_key), "-p", str(port), "-c", "none", "-m", "hmac-sha2-256", "x@" + LOOPBACK, "true"],
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                env={**os.environ, "HOME": str(self.base), "HAMS_SSH_CALL": "K6BP", "HAMS_SSH_CERT_FILE": str(self.base / "cert.pem"), "HAMS_SSH_CERT_CHECK": str(self.stub)})
            conn, _ = listener.accept()
            with conn:
                conn.sendall(b"SSH-2.0-nostrict\r\n" + kexinit_without_strict_kex())
                _, err = client.communicate(timeout=30)
        self.assertNotEqual(client.returncode, 0)
        self.assertIn("does not offer strict key exchange", err)


class StockConfigOffersNoNone(unittest.TestCase):
    """Preprocessor-level check, no build: the patched cipher table of the pinned source, preprocessed WITHOUT localoptions.h (so without
    HAMS_SSH_NONE), has no "none" cipher; with -DHAMS_SSH_NONE it is the only entry. Needs the tarball in the build script's cache (downloads it once)."""

    def cipher_table(self, *defines):
        script = (HERE / "build_hams_dropbear.sh").read_text()
        version = re.search(r"^VERSION=(\S+)", script, re.M).group(1)
        sha = re.search(r"^SHA256=(\S+)", script, re.M).group(1)
        tarball = pathlib.Path.home() / ".cache/hams/hams-ssh" / f"dropbear-{version}.tar.bz2"
        if not tarball.exists():
            tarball.parent.mkdir(parents=True, exist_ok=True)
            subprocess.run(["curl", "-fsSL", "-o", str(tarball) + ".part", f"https://matt.ucc.asn.au/dropbear/releases/dropbear-{version}.tar.bz2"], check=True)
            os.replace(str(tarball) + ".part", tarball)
        with tempfile.TemporaryDirectory() as tmp:
            subprocess.run(["tar", "-xjf", str(tarball), "-C", tmp], check=True)
            src = pathlib.Path(tmp) / f"dropbear-{version}"
            for patch in sorted((HERE / "patches").glob("*.patch")):
                subprocess.run(["patch", "-p1", "-s", "-d", str(src), "-i", str(patch)], check=True)
            self.assertEqual(hashlib.sha256(tarball.read_bytes()).hexdigest(), sha)
            subprocess.run(["./configure", "--enable-bundled-libtom", "--disable-zlib"], cwd=src, check=True, capture_output=True)
            subprocess.run(["make", "default_options_guard.h"], cwd=src, check=True, capture_output=True)
            text = subprocess.run(["cc", "-E", "-P", "-I.", "-Isrc", "-Ilibtomcrypt/src/headers", "-Ilibtommath", *defines, "src/common-algo.c"], cwd=src, check=True, capture_output=True, text=True).stdout
        return re.search(r"algo_type sshciphers\[\] = \{.*?\n\};", text, re.S).group(0)

    def test_stock_config_does_not_offer_none(self):
        table = self.cipher_table()
        self.assertNotIn('"none"', table)
        self.assertIn("aes128-ctr", table)

    def test_none_build_offers_only_none(self):
        table = self.cipher_table("-DHAMS_SSH_NONE")
        self.assertIn('"none"', table)
        self.assertNotIn("aes128-ctr", table)


if __name__ == "__main__":
    unittest.main()
