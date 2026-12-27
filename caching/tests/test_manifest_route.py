# SPDX-License-Identifier: AGPL-3.0-or-later
import struct

from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestManifestRoute(HamsHttpCase):
    """/manifest.json for an anonymous visitor: shape, and the defaults when the website sets no colours."""

    def test_unset_colours_fall_back_to_defaults(self):
        # Tests [@ANCHOR: caching:COMM_pwa_manifest]
        website = self.env["website"].get_current_website()
        website.write({"caching_pwa_theme_color": False, "caching_pwa_background_color": False})
        self.authenticate(None, None)
        response = self.url_open("/manifest.json")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.headers["Content-Type"].split(";")[0], "application/json")
        data = response.json()
        self.assertEqual(data["theme_color"], "#875A7B")
        self.assertEqual(data["background_color"], "#ffffff")
        self.assertEqual(data["name"], data["short_name"])
        self.assertEqual(data["start_url"], "/")
        self.assertEqual(data["display"], "standalone")
        self.assertEqual(data["icons"][0]["src"], "/web/static/img/logo.png")

    def test_icon_size_matches_served_file(self):
        # Tests [@ANCHOR: caching:COMM_pwa_manifest]
        self.authenticate(None, None)
        icon = self.url_open("/manifest.json").json()["icons"][0]
        png = self.url_open(icon["src"]).content
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
        width, height = struct.unpack(">II", png[16:24])
        self.assertEqual(icon["sizes"], "%dx%d" % (width, height))

    def test_page_links_exactly_one_manifest(self):
        # Tests [@ANCHOR: caching:COMM_pwa_manifest]
        self.authenticate(None, None)
        html = self.url_open("/offline").text
        self.assertEqual(html.count('rel="manifest"'), 1)
        # With a theme that ships its own manifest the one link is the theme's; the caching link is then replaced.
        view = self.env.ref("caching.layout_manifest_link")
        self.assertIn('href="/manifest.json"', view.arch_db)

    def test_post_is_refused(self):
        # Tests [@ANCHOR: caching:COMM_pwa_manifest]
        response = self.url_open("/manifest.json", data={"a": "b"}, method="POST")
        self.assertIn(response.status_code, (400, 403, 404, 405))
