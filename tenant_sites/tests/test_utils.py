# SPDX-License-Identifier: AGPL-3.0-or-later
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests import tagged

from .. import utils


@tagged("post_install", "-at_install", "tenant_sites")
class TestTenantSitesUtils(HamsTransactionCase):
    # [@ANCHOR: tenant_sites:COMM_test_normalize_host]
    def test_normalize_host(self):
        # Tests [@ANCHOR: tenant_sites:COMM_normalize_host]
        self.assertEqual(utils.normalize_host("Example.COM"), "example.com")
        self.assertEqual(utils.normalize_host("example.com:8069"), "example.com")
        self.assertEqual(utils.normalize_host("example.com."), "example.com")
        self.assertEqual(utils.normalize_host("bücher.example"), "xn--bcher-kva.example")
        for bad in ("", None, "10.1.2.3", "[::1]", "a b.example", "-a.example", "x.example:abc",
                    "a" * 64 + ".example", 5, "a\n.example.com", "a.b\n.example.com", "1\n.comcom",
                    "a.example\ncom", "a\r.example.com", "a.example.com\n.org"):
            self.assertEqual(utils.normalize_host(bad), "", bad)
        self.assertEqual(utils.normalize_host(" example.com\n"), "example.com")  # outer white space is stripped
        self.assertEqual(utils.normalize_host("localhost"), "")  # burn-ignore-ssrf-test-value: classification input

    # [@ANCHOR: tenant_sites:COMM_test_original_host]
    def test_original_host_ignores_the_forwarded_rewrite(self):
        # Tests [@ANCHOR: tenant_sites:COMM_original_host]
        environ = {"HTTP_HOST": "b.example", "werkzeug.proxy_fix.orig": {"HTTP_HOST": "a.example"}}
        self.assertEqual(utils.original_host(environ), "a.example")
        self.assertEqual(utils.original_host({"HTTP_HOST": "c.example"}), "c.example")
        self.assertEqual(utils.original_host({}), "")

    # [@ANCHOR: tenant_sites:COMM_test_host_matches]
    # [@ANCHOR: tenant_sites:COMM_test_valid_host_pattern]
    def test_host_patterns(self):
        # Tests [@ANCHOR: tenant_sites:COMM_host_matches]
        # Tests [@ANCHOR: tenant_sites:COMM_valid_host_pattern]
        patterns = ("example.com", "*.example.com")
        self.assertTrue(utils.host_matches("example.com", patterns))
        self.assertTrue(utils.host_matches("a.example.com", patterns))
        self.assertTrue(utils.host_matches("a.b.example.com", patterns))
        self.assertFalse(utils.host_matches("notexample.com", patterns))
        self.assertFalse(utils.host_matches("example.com.evil.example", patterns))
        self.assertFalse(utils.host_matches("example.com", ("*.example.com",)))
        self.assertFalse(utils.host_matches("anything.example", ()))
        self.assertEqual(utils.normalize_host_pattern(" *.Example.com "), "*.example.com")
        self.assertEqual(utils.normalize_host_pattern("Example.com"), "example.com")
        self.assertEqual(utils.normalize_host_pattern("*.example.com.."), "*.example.com")
        self.assertEqual(utils.normalize_host_pattern("*."), "")
        self.assertEqual(utils.normalize_host_pattern("*"), "")

    # [@ANCHOR: tenant_sites:COMM_test_tenant_path_allowed]
    def test_tenant_path_allow_list(self):
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_path_allowed]
        allowed = ("/", "/blog", "/blog/news-1/post-2", "/web/assets/1/abc/web.assets_frontend.min.css",
                   "/web/image/12/image_1024", "/web/content/5", "/web/static/lib/x.js",
                   "/website/static/src/img/a.png", "/theme_x/static/a.css", "/robots.txt", "/sitemap.xml",
                   "/sitemap-1.xml", "/favicon.ico", "/feed",
                   "/website/translations")  # Odoo's frontend JS fetches its translations here (404 on tenants until allowed)
        for path in allowed:
            self.assertTrue(utils.tenant_path_allowed(path), path)
        refused = ["/odoo", "/odoo/action-1", "/jsonrpc", "/xmlrpc/2/common", "/json/2/res.users", "/websocket",
                   "/website/info", "/website/force/1", "/@/", "/my", "/my/home", "/shop", "/blogger", "/about",
                   "/longpolling/poll", "/mail/x", "/robots.txt/x", "",
                   "/feed/x", "/feed\n", "/website/translations/x", "/website/translations\n", "/\n", "/robots.txt\n", "/favicon.ico\n", "/blog\n", "/sitemap.xml\n"]
        # The /web/ backend paths, each tagged: they are test data for the allow-list, not navigation.
        refused.append("/web")  # burn-ignore-route: refused-path test data
        refused.append("/web/login")
        refused.append("/web/database/manager")
        refused.append("/web/session/x")
        refused.append("/web/dataset/call_kw")
        refused.append("/web/webclient/version_info")  # burn-ignore-route: refused-path test data
        for path in refused:
            self.assertFalse(utils.tenant_path_allowed(path), path)

    def test_tenant_path_allow_list_frontend_get_routes(self):
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_path_allowed]
        for path in ("/web/bundle/web.assets_frontend", "/website/lang/fr_FR", "/website/social/facebook",  # burn-ignore-route: allow-list test data
                     "/website/search", "/website/search/page/2", "/website/search/pages",
                     "/googleabcdefghijklmnop.html"):
            self.assertTrue(utils.tenant_path_allowed(path), path)
        for path in ("/web/bundle", "/web/bundle/a/b", "/website/lang", "/website/lang/fr/x", "/website/social/a/b",  # burn-ignore-route: allow-list test data
                     "/website/searchx", "/google123.html", "/googleabcdefghijklmnop.html\n", "/website/lang/fr\n"):
            self.assertFalse(utils.tenant_path_allowed(path), path)

    def test_tenant_path_allow_list_background_shapes(self):
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_path_allowed]
        # perens.com and postopen.org answered 404 for their section background shapes.
        for path in ("/html_editor/shape/html_builder/Origins/01.svg", "/web_editor/shape/html_builder/Origins/01.svg"):
            self.assertTrue(utils.tenant_path_allowed(path), path)
            self.assertTrue(utils.tenant_module_allowed(path, "odoo.addons.html_editor.controllers.main"), path)
        for path in ("/html_editor/shape/", "/html_editor/shape/x", "/html_editor/shape/a/b.svg\n", "/html_editor/attachment/add_data",
                     "/html_editor/image_shape/k/m/f.svg", "/html_editor/generate_text"):
            self.assertFalse(utils.tenant_path_allowed(path), path)

    # [@ANCHOR: tenant_sites:COMM_test_strip_lang_prefix]
    def test_strip_lang_prefix(self):
        # Tests [@ANCHOR: tenant_sites:COMM_strip_lang_prefix]
        codes = {"en", "fr", "pt_BR"}
        for path, expected in (("/fr/blog", "/blog"), ("/fr", "/"), ("/fr/", "/"), ("/pt_BR/blog/a/b", "/blog/a/b"),
                               ("/blog", "/blog"), ("/frx/blog", "/frx/blog"), ("/de/blog", "/de/blog"), ("/", "/"), ("", "")):
            self.assertEqual(utils.strip_lang_prefix(path, codes), expected, path)
        for path in ("/fr/blog", "/fr", "/fr/", "/pt_BR/blog/a"):
            self.assertTrue(utils.tenant_path_allowed(utils.strip_lang_prefix(path, codes)), path)
        for path in ("/fr/odoo", "/fr/my/home", "/fr/jsonrpc"):
            self.assertFalse(utils.tenant_path_allowed(utils.strip_lang_prefix(path, codes)), path)

    # [@ANCHOR: tenant_sites:COMM_test_tenant_module_allowed]
    def test_tenant_module_allow_list(self):
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_module_allowed]
        self.assertTrue(utils.tenant_module_allowed("/", "odoo.addons.website.controllers.main"))
        self.assertFalse(utils.tenant_module_allowed("/", "odoo.addons.web.controllers.home"))
        # The stock blog routes as overridden by user_websites (perens.com /blog outage).
        blog_urls = "odoo.addons.user_websites.controllers.blog_urls"
        self.assertTrue(utils.tenant_module_allowed("/blog", blog_urls))
        self.assertFalse(utils.tenant_path_allowed("/k6bp/blog/post-1"))
        self.assertFalse(utils.tenant_module_allowed("/k6bp", "odoo.addons.user_websites.controllers.main"))
        self.assertFalse(utils.tenant_module_allowed("/robots.txt", "odoo.addons.web.controllers.home"))
        self.assertTrue(utils.tenant_module_allowed("/blog", "odoo.addons.website_blog.controllers.main"))
        # ham_init's /feed redirect to a tenant's blog feed (postopen.org /feed answered 404 until it was allowed here);
        # the rest of ham_init stays refused on a tenant host.
        self.assertTrue(utils.tenant_module_allowed("/feed", "odoo.addons.ham_init.controllers.site_feed"))
        # ham_init's overrides of the website's `/` call super() for tenant hosts, so they may answer `/` (only `/`).
        self.assertTrue(utils.tenant_module_allowed("/", "odoo.addons.ham_init.controllers.ham_net_site"))
        self.assertTrue(utils.tenant_module_allowed("/", "odoo.addons.ham_init.controllers.crawler_host"))
        self.assertFalse(utils.tenant_module_allowed("/robots.txt", "odoo.addons.ham_init.controllers.ham_net_site"))
        self.assertFalse(utils.tenant_module_allowed("/crawler", "odoo.addons.ham_init.controllers.crawler_host"))
        self.assertTrue(utils.tenant_module_allowed("/web/image/1", "odoo.addons.web.controllers.binary"))
        self.assertFalse(utils.tenant_module_allowed("/blog", "odoo.addons.user_websites.controllers.main"))
        self.assertFalse(utils.tenant_module_allowed("/blog", "odoo.addons.ham_shack.controllers.main"))
        self.assertFalse(utils.tenant_module_allowed("/blog", ""))
        self.assertFalse(utils.tenant_module_allowed("/blog", "odoo.addons.website_sale.controllers.main"))
