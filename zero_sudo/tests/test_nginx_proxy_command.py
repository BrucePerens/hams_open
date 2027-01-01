# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""`test.py --nginx-front`: the nginx configuration written for one test class."""
import os
import shutil
import tempfile

from odoo.tests.common import BaseCase, tagged

from .common import _nginx_proxy_command


@tagged("post_install", "-at_install")
class TestNginxProxyCommand(BaseCase):
    # Tests [@ANCHOR: zero_sudo:nginx_proxy_command]
    def test_the_template_is_filled_in_for_the_class(self):
        with tempfile.NamedTemporaryFile("w", encoding="utf-8") as template:
            template.write("@DIR@ @HTTPS@ @INNER@ @ODOO@ @CERT@ @KEY@")
            template.flush()
            command = _nginx_proxy_command(template.name, "TestNginxProxyCommand", "/c.pem", "/k.pem", 8069)
        directory = os.path.dirname(command[2])
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        with open(command[2], encoding="utf-8") as handle:
            words = handle.read().split()
        self.assertEqual(command[0], "/usr/sbin/nginx")
        self.assertEqual(words[0], directory)
        self.assertEqual(words[1], "127.0.0.1:8443")  # burn-ignore: the proxy listens on loopback
        self.assertNotEqual(words[2], words[1])
        self.assertEqual(words[3:], ["127.0.0.1:8069", "/c.pem", "/k.pem"])  # burn-ignore: loopback
