# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later

"""
Tests for the missing-intermediate repair in `zero_sudo/daemon/ssrf_safe_fetch.py`: a locally generated
root CA / intermediate CA / leaf, a real local HTTPS server that sends ONLY the leaf, and a real local HTTP
server that serves the intermediate at the leaf's AIA CA-Issuers URL. The client context trusts only the
generated root, exactly as the system store would trust a public root.
"""

import datetime
import http.server
import socket
import ssl
import tempfile
import threading
import urllib.error
import urllib.request

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import AuthorityInformationAccessOID, ExtendedKeyUsageOID, NameOID

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.zero_sudo.daemon import ssrf_safe_fetch as sf

_NOW = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
_PEM = serialization.Encoding.PEM
_DER = serialization.Encoding.DER


def _name(common_name):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, common_name)])


def _make_cert(subject, subject_key, issuer, issuer_key, ca, host=None, aia_url=None, expired=False, path_length=None):
    not_before = _NOW - datetime.timedelta(days=(30 if expired else 1))
    not_after = _NOW - datetime.timedelta(days=(1 if expired else -30))
    builder = (
        x509.CertificateBuilder()
        .subject_name(_name(subject))
        .issuer_name(_name(issuer))
        .public_key(subject_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(not_before)
        .not_valid_after(not_after)
        .add_extension(x509.BasicConstraints(ca=ca, path_length=path_length), critical=True)
        .add_extension(x509.SubjectKeyIdentifier.from_public_key(subject_key.public_key()), critical=False)
        .add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(issuer_key.public_key()), critical=False)
    )
    if ca:
        builder = builder.add_extension(
            x509.KeyUsage(False, False, False, False, False, True, True, False, False), critical=True
        )
    else:
        builder = builder.add_extension(x509.SubjectAlternativeName([x509.DNSName(host)]), critical=False)
        builder = builder.add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), critical=False)
    if aia_url:
        builder = builder.add_extension(
            x509.AuthorityInformationAccess(
                [x509.AccessDescription(AuthorityInformationAccessOID.CA_ISSUERS, x509.UniformResourceIdentifier(aia_url))]
            ),
            critical=False,
        )
    return builder.sign(issuer_key, hashes.SHA256())


class _AiaHandler(http.server.BaseHTTPRequestHandler):
    documents = {}
    hits = []

    def do_GET(self):
        _AiaHandler.hits.append(self.path)
        body = _AiaHandler.documents.get(self.path)
        if body is None:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        pass


class _OkHandler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, fmt, *args):
        pass


@tagged("post_install", "-at_install")
class TestSsrfSafeFetchAia(HamsTransactionCase):

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.root_key = ec.generate_private_key(ec.SECP256R1())
        cls.root = _make_cert("Test Root", cls.root_key, "Test Root", cls.root_key, True)
        cls.inter_key = ec.generate_private_key(ec.SECP256R1())
        cls.inter = _make_cert("Test Intermediate", cls.inter_key, "Test Root", cls.root_key, True, path_length=0)
        cls.rogue_key = ec.generate_private_key(ec.SECP256R1())
        cls.rogue = _make_cert("Rogue Root", cls.rogue_key, "Rogue Root", cls.rogue_key, True)
        cls.leaf_key = ec.generate_private_key(ec.SECP256R1())
        cls.hostname = "aia-test.invalid"
        cls.aia_host = "aia-files.invalid"
        cls._cleanups_dir = tempfile.TemporaryDirectory(prefix="ssrf_safe_fetch_aia_")
        cls.addClassCleanup(cls._cleanups_dir.cleanup)

        cls.aia_httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _AiaHandler)  # burn-ignore-self-hosted-server: this test spawns its own local server and connects to it in the same process
        cls.aia_port = cls.aia_httpd.server_address[1]
        cls._aia_thread = threading.Thread(target=cls.aia_httpd.serve_forever, daemon=True)  # burn-ignore-test-daemon-thread: shut down and joined in tearDownClass
        cls._aia_thread.start()
        cls.aia_url = f"http://{cls.aia_host}:{cls.aia_port}/inter.der"

        cls.client_context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        cls.client_context.load_verify_locations(cadata=cls.root.public_bytes(_PEM).decode())
        cls._https_servers = []

    @classmethod
    def tearDownClass(cls):
        for httpd, thread in cls._https_servers:
            httpd.shutdown()
            httpd.server_close()
            thread.join(timeout=5.0)
        cls.aia_httpd.shutdown()
        cls.aia_httpd.server_close()
        cls._aia_thread.join(timeout=5.0)
        super().tearDownClass()

    def setUp(self):
        super().setUp()
        _AiaHandler.documents = {"/inter.der": self.inter.public_bytes(_DER), "/inter.pem": self.inter.public_bytes(_PEM)}
        _AiaHandler.hits = []
        sf._aia_cache.clear()

        real_getaddrinfo = socket.getaddrinfo

        def fake_getaddrinfo(host, *args, **kwargs):
            if host.endswith(".invalid"):
                return [(socket.AF_INET, socket.SOCK_STREAM, socket.IPPROTO_TCP, "", ("127.0.0.1", 0))]  # burn-ignore-self-hosted-server: pins to the local test servers started in this process
            return real_getaddrinfo(host, *args, **kwargs)

        self.safe_patch("socket.getaddrinfo", side_effect=fake_getaddrinfo)
        self.safe_patch_object(sf, "is_ssrf_safe_public_ip", return_value=True)

    def _serve_leaf_only(self, leaf, key=None):
        """A real HTTPS server that sends ONLY `leaf` (no intermediate); returns its port."""
        directory = self._cleanups_dir.name
        cert_path = f"{directory}/leaf-{len(self._https_servers)}.pem"
        key_path = f"{directory}/leaf-{len(self._https_servers)}.key"
        with open(cert_path, "wb") as handle:
            handle.write(leaf.public_bytes(_PEM))
        with open(key_path, "wb") as handle:
            handle.write((key or self.leaf_key).private_bytes(_PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
        server_context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server_context.load_cert_chain(cert_path, key_path)
        httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _OkHandler)  # burn-ignore-self-hosted-server: this test spawns its own local server and connects to it in the same process
        httpd.socket = server_context.wrap_socket(httpd.socket, server_side=True)
        thread = threading.Thread(target=httpd.serve_forever, daemon=True)  # burn-ignore-test-daemon-thread: shut down and joined in tearDownClass
        thread.start()
        self.__class__._https_servers.append((httpd, thread))
        return httpd.server_address[1]

    def _fetch(self, port, host=None):
        request = urllib.request.Request(f"https://{host or self.hostname}:{port}/")
        with sf.urlopen_ssrf_safe(request, "aia-test", https_only=True, ssl_context=self.client_context, timeout=10) as response:
            return response.read()

    def _leaf(self, **kwargs):
        kwargs.setdefault("host", self.hostname)
        return _make_cert(self.hostname, self.leaf_key, "Test Intermediate", self.inter_key, False, **kwargs)

    def _verify_code(self, port, host=None):
        with self.assertRaises(urllib.error.URLError) as caught:
            self._fetch(port, host)
        self.assertIsInstance(caught.exception.reason, ssl.SSLCertVerificationError)
        return caught.exception.reason.verify_code

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_https_open]
    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_verified_intermediate]
    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_parse_certificate]
    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_ca_issuer_urls]
    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_is_ip_literal]
    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_peer_certificate_der]
    def test_a_leaf_sent_without_its_intermediate_verifies_through_the_aia_url(self):
        port = self._serve_leaf_only(self._leaf(aia_url=self.aia_url))
        self.assertEqual(self._fetch(port), b"ok")
        self.assertEqual(_AiaHandler.hits, ["/inter.der"])

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_fetch_aia_certificate]
    def test_a_pem_intermediate_is_accepted_and_the_download_is_cached_by_url(self):
        url = f"http://{self.aia_host}:{self.aia_port}/inter.pem"
        port = self._serve_leaf_only(self._leaf(aia_url=url))
        self.assertEqual(self._fetch(port), b"ok")
        self.assertEqual(self._fetch(port), b"ok")
        self.assertEqual(_AiaHandler.hits, ["/inter.pem"])

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_https_open]
    def test_a_leaf_without_an_aia_url_still_fails_as_an_unknown_issuer(self):
        port = self._serve_leaf_only(self._leaf())
        self.assertEqual(self._verify_code(port), 20)
        self.assertEqual(_AiaHandler.hits, [])

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_verified_intermediate]
    def test_an_aia_intermediate_from_an_untrusted_ca_is_never_accepted(self):
        rogue_inter_key = ec.generate_private_key(ec.SECP256R1())
        rogue_inter = _make_cert("Rogue Intermediate", rogue_inter_key, "Rogue Root", self.rogue_key, True, path_length=0)
        leaf = _make_cert(self.hostname, self.leaf_key, "Rogue Intermediate", rogue_inter_key, False, host=self.hostname, aia_url=self.aia_url)
        _AiaHandler.documents["/inter.der"] = rogue_inter.public_bytes(_DER)
        port = self._serve_leaf_only(leaf)
        self.assertEqual(self._verify_code(port), 20)

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_verified_intermediate]
    def test_a_self_signed_leaf_naming_an_aia_url_still_fails(self):
        leaf = _make_cert(self.hostname, self.leaf_key, self.hostname, self.leaf_key, False, host=self.hostname, aia_url=self.aia_url)
        port = self._serve_leaf_only(leaf)
        self.assertIn(self._verify_code(port), (18, 19))
        self.assertEqual(_AiaHandler.hits, [])

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_verified_intermediate]
    def test_an_expired_leaf_still_fails(self):
        port = self._serve_leaf_only(self._leaf(aia_url=self.aia_url, expired=True))
        # OpenSSL reports the missing issuer before the expiry; either way the fetch fails and the repair refuses it.
        self.assertIn(self._verify_code(port), (10, 20))

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_verified_intermediate]
    def test_a_hostname_mismatch_still_fails_even_when_the_intermediate_is_found(self):
        port = self._serve_leaf_only(self._leaf(aia_url=self.aia_url))
        with self.assertRaises(urllib.error.URLError) as caught:
            self._fetch(port, host="other-name.invalid")
        self.assertIsInstance(caught.exception.reason, ssl.SSLCertVerificationError)

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_fetch_aia_certificate]
    def test_the_aia_download_refuses_other_schemes_oversize_and_garbage_bodies(self):
        label = "aia-test"
        self.assertIsNone(sf._fetch_aia_certificate("ldap://example.invalid/x", label))
        self.assertIsNone(sf._fetch_aia_certificate("file:///etc/passwd", label))
        base = f"http://{self.aia_host}:{self.aia_port}"
        _AiaHandler.documents["/big"] = b"\0" * (sf.AIA_MAX_BYTES + 1)
        _AiaHandler.documents["/junk"] = b"not a certificate"
        self.assertIsNone(sf._fetch_aia_certificate(f"{base}/big", label))
        self.assertIsNone(sf._fetch_aia_certificate(f"{base}/junk", label))
        self.assertIsNone(sf._fetch_aia_certificate(f"{base}/missing", label))
        self.assertEqual(sf._fetch_aia_certificate(f"{base}/inter.der", label), self.inter.public_bytes(_DER))

    # Tests [@ANCHOR: zero_sudo:ssrf_safe_fetch_fetch_aia_certificate]
    def test_the_aia_download_is_ssrf_checked_like_any_other_fetch(self):
        self.safe_patch_object(sf, "is_ssrf_safe_public_ip", return_value=False)
        self.assertIsNone(sf._fetch_aia_certificate(self.aia_url, "aia-test"))
        self.assertEqual(_AiaHandler.hits, [])
