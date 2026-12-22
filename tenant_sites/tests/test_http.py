# SPDX-License-Identifier: AGPL-3.0-or-later
import functools
import re
from types import SimpleNamespace
from unittest.mock import patch
from urllib.parse import urlsplit

from werkzeug.serving import WSGIRequestHandler

from odoo.addons.edge_routing.tests.slug_holder import slug_holder
from odoo.addons.tenant_sites import utils
from odoo.addons.tenant_sites.models.ir_http import _rule_module, _tenant_rules
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tools import config
from odoo.tests import tagged

# Every request Cloudflare forwards carries CF-Ray; the tests send it too, so they walk the same
# path as production. Classification depends only on the Host, so a request without CF-Ray for a
# real domain name is classified the same way (that is how an operator checks a site over loopback).
VIA_CLOUDFLARE = {"CF-Ray": "test-SJC"}
LOOPBACK_STYLE_HOSTS = (  # burn-ignore-ssrf-test-value: Host header values, never connected to
    "127.0.0.1",  # burn-ignore-ssrf-test-value
    "localhost",  # burn-ignore-ssrf-test-value
    "odoo",
    "10.99.0.1",
)
TENANT = "tenant.example"
MAIN = "main.example"


@tagged("post_install", "-at_install", "tenant_sites")
class TestTenantSitesHttp(HamsHttpCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        env = cls.env
        cls.main_website = env["website"].search([], order="sequence, id", limit=1)
        cls.tenant_website = env["website"].create({"name": "Tenant", "domain": f"https://{TENANT}"})
        env["tenant.site"].create(
            {
                "name": "Tenant",
                "website_id": cls.tenant_website.id,
                "host_ids": [(0, 0, {"name": TENANT}), (0, 0, {"name": f"www.{TENANT}"})],
            }
        )
        env["tenant.site.own.host"].create([{"name": MAIN}, {"name": f"*.{MAIN}"}])
        cls.tenant_page = cls._page("/tenant-only", "TENANT-ONLY-CONTENT", cls.tenant_website.id)
        cls.main_page = cls._page("/main-only", "MAIN-ONLY-CONTENT", cls.main_website.id)
        cls.shared_page = cls._page("/shared-page", "SHARED-CONTENT", False)
        cls.tenant_blog = env["blog.blog"].create({"name": "Tenant Blog", "website_id": cls.tenant_website.id})
        cls.main_blog = env["blog.blog"].create({"name": "Main Blog", "website_id": cls.main_website.id})
        cls.shared_blog = env["blog.blog"].create({"name": "Shared Blog", "website_id": False})
        posts = {}
        for blog, title in ((cls.tenant_blog, "Tenant Post"), (cls.main_blog, "Main Post"),
                            (cls.shared_blog, "Shared Post")):
            posts[title] = env["blog.post"].create({"name": title, "blog_id": blog.id, "is_published": True})
        cls.tenant_post, cls.main_post, cls.shared_post = posts.values()
        env["website.rewrite"].create(
            {"name": "tenant redirect", "url_from": "/old", "url_to": "/tenant-only", "redirect_type": "301",
             "website_id": cls.tenant_website.id}
        )
        env["website.rewrite"].create(
            {"name": "shared redirect", "url_from": "/shared-old", "url_to": "/tenant-only", "redirect_type": "301",
             "website_id": False}
        )

    @classmethod
    def _page(cls, url, text, website_id):
        view = cls.env["ir.ui.view"].create(
            {
                "name": f"test {url}",
                "type": "qweb",
                "key": f"tenant_sites.test_{url.strip('/').replace('-', '_')}",
                "arch_db": f'<t t-call="website.layout"><div id="wrap">{text}</div></t>',
            }
        )
        return cls.env["website.page"].create(
            {"url": url, "is_published": True, "website_id": website_id, "view_id": view.id}
        )

    def get(self, path, host, **kw):
        headers = dict(VIA_CLOUDFLARE, Host=host, **kw.pop("headers", {}))
        return self.url_open(path, headers=headers, allow_redirects=False, **kw)

    # [@ANCHOR: tenant_sites:COMM_test_match_guard]
    # [@ANCHOR: tenant_sites:COMM_test_tenant_match]
    # [@ANCHOR: tenant_sites:COMM_test_route_module]
    # [@ANCHOR: tenant_sites:COMM_test_refuse]
    def test_tenant_serves_its_own_page_and_nothing_of_the_main_site(self):
        # Tests [@ANCHOR: tenant_sites:COMM_match_guard]
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_match]
        # Tests [@ANCHOR: tenant_sites:COMM_route_module]
        # Tests [@ANCHOR: tenant_sites:COMM_refuse]
        for host in (TENANT, f"www.{TENANT}", f"WWW.{TENANT}:443"):
            response = self.get("/tenant-only", host)
            self.assertEqual(response.status_code, 200, host)
            self.assertIn("TENANT-ONLY-CONTENT", response.text)
        self.assertEqual(self.get("/main-only", TENANT).status_code, 404)
        self.assertEqual(self.get("/shared-page", TENANT).status_code, 404)
        self.assertEqual(self.get("/privacy", TENANT).status_code, 404)
        self.assertEqual(self.get("/tenant-only", MAIN).status_code, 404)
        self.assertEqual(self.get("/main-only", MAIN).status_code, 200)
        self.assertEqual(self.get("/shared-page", MAIN).status_code, 200)

    def test_tenant_language_prefix_is_judged_like_the_plain_path(self):
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_match]
        # Odoo redirects the default language's prefix (/en) to the plain path; the allow-list used to refuse it first.
        for host in (TENANT, MAIN):
            response = self.get("/en", host)
            self.assertIn(response.status_code, (301, 302, 303), host)
            self.assertTrue(response.headers["Location"].endswith("/"), response.headers["Location"])
        self.assertEqual(self.get("/en/odoo", TENANT).status_code, 404)

    # [@ANCHOR: tenant_sites:COMM_test_scoped_page_info]
    # [@ANCHOR: tenant_sites:COMM_test_serve_redirect]
    def test_tenant_redirects_are_its_own(self):
        # Tests [@ANCHOR: tenant_sites:COMM_scoped_page_info]
        # Tests [@ANCHOR: tenant_sites:COMM_serve_redirect]
        # Tests [@ANCHOR: tenant_sites_scoped_content_website_rewrite]
        own = self.get("/old", TENANT)
        self.assertEqual(own.status_code, 301)
        self.assertTrue(own.headers["Location"].endswith("/tenant-only"), own.headers["Location"])
        self.assertEqual(self.get("/shared-old", TENANT).status_code, 404)

    # [@ANCHOR: tenant_sites:test_ensure_request_uri]
    # Tests [@ANCHOR: tenant_sites_ir_http_ir_http]
    def test_a_request_without_request_uri_is_a_404_not_a_server_error(self):
        # Tests [@ANCHOR: tenant_sites:ensure_request_uri]
        # Tickets 134 and 136 (2026-11-03): nginx's prefix `location /websocket` also sends /websocket.js and
        # /websocket.js.map to Odoo's gevent worker, whose WSGI server (unlike werkzeug's) sets no REQUEST_URI, and the
        # website module's _serve_redirect read environ['REQUEST_URI'] unguarded: KeyError, HTTP 500.
        real = WSGIRequestHandler.make_environ

        def without_request_uri(handler):
            environ = real(handler)
            environ.pop("REQUEST_URI", None)
            return environ

        self.safe_patch_object(WSGIRequestHandler, "make_environ", without_request_uri)
        for host in (MAIN, TENANT):
            for path in ("/websocket.js", "/websocket.js.map", "/old?a=b"):
                response = self.get(path, host)
                self.assertNotEqual(response.status_code, 500, (host, path))
        self.assertEqual(self.get("/websocket.js", MAIN).status_code, 404)
        self.assertEqual(self.get("/old", TENANT).status_code, 301)  # the tenant's own redirect still works

    def test_a_routed_page_without_request_uri_renders(self):
        # Tests [@ANCHOR: tenant_sites:ensure_request_uri]
        # Gate round 56: a page that matches a route (/web/login), not only the fallback, renders the website layout,
        # whose canonical URL reads environ['REQUEST_URI'] unguarded: KeyError, HTTP 500.
        real = WSGIRequestHandler.make_environ

        def without_request_uri(handler):
            environ = real(handler)
            environ.pop("REQUEST_URI", None)
            return environ

        self.safe_patch_object(WSGIRequestHandler, "make_environ", without_request_uri)
        self.assertEqual(self.get("/web/login", MAIN).status_code, 200)

    def test_tenant_serves_the_background_shape_but_not_other_editor_routes(self):
        # Tests [@ANCHOR: tenant_sites:COMM_tenant_path_allowed]
        # perens.com and postopen.org answered 404 for /html_editor/shape/..., so the section backgrounds were missing.
        path = "/html_editor/shape/html_builder/Origins/01.svg"
        response = self.get(path, TENANT)
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.headers["Content-Type"], "image/svg+xml")
        self.assertEqual(self.get(path, MAIN).status_code, 200)
        self.assertEqual(self.get("/html_editor/shape/html_builder/Origins/none.svg", TENANT).status_code, 404)
        self.assertEqual(self.get("/html_editor/generate_text", TENANT).status_code, 404)

    # Tests [@ANCHOR: tenant_sites_scoped_content_blog_post]
    def test_tenant_blog_shows_only_its_own_posts(self):
        response = self.get("/blog", TENANT)
        if response.status_code == 302:  # a website with one blog goes straight to it
            response = self.get(urlsplit(response.headers["Location"]).path, TENANT)
        self.assertEqual(response.status_code, 200)
        self.assertIn("Tenant Post", response.text)
        self.assertNotIn("Main Post", response.text)
        self.assertNotIn("Shared Post", response.text)
        main_response = self.get("/blog", MAIN)
        self.assertIn("Main Post", main_response.text)
        self.assertIn("Shared Post", main_response.text)
        self.assertNotIn("Tenant Post", main_response.text)

    # [@ANCHOR: tenant_sites:COMM_test_scoped_search]
    # [@ANCHOR: tenant_sites:COMM_test_scoped_access]
    # Tests [@ANCHOR: tenant_sites_scoped_content_blog_blog]
    # Tests [@ANCHOR: tenant_sites_scoped_content_tenant_site_scoped_mixin]
    def test_a_post_named_in_the_url_must_belong_to_the_tenant_website(self):
        # Tests [@ANCHOR: tenant_sites:COMM_scoped_search]
        # Tests [@ANCHOR: tenant_sites:COMM_scoped_access]
        own = self.get(self.tenant_post.website_url, TENANT)
        self.assertEqual(own.status_code, 200)
        self.assertIn("Tenant Post", own.text)
        for post in (self.shared_post, self.main_post):
            refused = self.get(post.website_url, TENANT)
            self.assertEqual(refused.status_code, 404, post.website_url)
            self.assertNotIn(post.name, refused.text)
        # Outside a tenant request nothing is filtered: the same lookups see every blog.
        self.assertEqual(len(self.env["blog.blog"].search([("id", "in", [self.tenant_blog.id, self.shared_blog.id])])), 2)
        self.assertEqual(self.get(self.shared_post.website_url, MAIN).status_code, 200)

    # [@ANCHOR: tenant_sites:COMM_test_scoped_tags]
    def test_a_blog_tag_of_another_website_is_not_known_on_a_tenant_host(self):
        # Tests [@ANCHOR: tenant_sites:COMM_scoped_tags]
        # Tests [@ANCHOR: tenant_sites:COMM_scoped_tag_exists]
        # Tests [@ANCHOR: tenant_sites:COMM_scoped_tag_search]
        # Tests [@ANCHOR: tenant_sites_scoped_content_blog_tag]
        # Odoo answers /blog/tag/<anything>-<id> with a redirect to the tag's real slug, so any tag id gave away the
        # name of a tag used only on the main site (the tag URL must name a blog: with one blog Odoo
        # redirects /blog/tag/... to it first).
        env = self.env
        main_tag = env["blog.tag"].create({"name": "MainOnlyTag"})
        own_tag = env["blog.tag"].create({"name": "TenantOwnTag"})
        self.main_post.tag_ids = main_tag
        self.tenant_post.tag_ids = own_tag
        tenant_blog_path = f"/blog/{env['ir.http']._slug(self.tenant_blog)}"
        refused = self.get(f"{tenant_blog_path}/tag/x-{main_tag.id}", TENANT)
        self.assertNotIn("mainonlytag", refused.headers.get("Location", "").lower())
        self.assertNotIn("MainOnlyTag", refused.text)
        own = self.get(f"{tenant_blog_path}/tag/x-{own_tag.id}", TENANT)
        self.assertIn("tenantowntag", own.headers.get("Location", "").lower())
        self.assertEqual(self.get(tenant_blog_path, TENANT).status_code, 200)
        self.assertEqual(len(env["blog.tag"].search([("id", "in", [main_tag.id, own_tag.id])])), 2)
        main_response = self.get(f"/blog/{env['ir.http']._slug(self.main_blog)}/tag/x-{main_tag.id}", MAIN)
        self.assertIn("mainonlytag", main_response.headers.get("Location", "").lower())

    def test_the_backend_and_login_do_not_exist_on_a_tenant_host(self):
        paths = ["/odoo", "/odoo/action-1", "/jsonrpc", "/xmlrpc/2/common", "/xmlrpc/2/object",
                 "/json/2/res.users", "/websocket", "/longpolling/poll", "/website/info", "/website/force/1",
                 "/@", "/my", "/my/home", "/shop", "/forum", "/event", "/mail/thread/messages",
                 "/web/static/../../etc/passwd"]
        # Backend paths, each tagged: they are refused-path test data, not navigation targets.
        paths.append("/web")  # burn-ignore-route: refused-path test data
        paths.append("/web/login")
        paths.append("/web/signup")
        paths.append("/web/database/manager")
        paths.append("/web/session/authenticate")
        paths.append("/web/dataset/call_kw")
        paths.append("/web/reset_password")  # burn-ignore-route: refused-path test data
        paths.append("/web/become")  # burn-ignore-route: refused-path test data
        paths.append("/web/webclient/version_info")  # burn-ignore-route: refused-path test data
        for path in paths:
            response = self.get(path, TENANT)
            self.assertEqual(response.status_code, 404, path)
            self.assertNotIn('type="password"', response.text.lower(), path)
            self.assertNotIn('href="/web/login"', response.text, path)  # the header has no "Sign in" link
            self.assertNotIn("Odoo", response.headers.get("Server", ""), path)

    # [@ANCHOR: tenant_sites:COMM_test_site_hides_login_link]
    def test_a_tenant_site_has_no_sign_in_link_and_the_main_site_keeps_its_own(self):
        # Tests [@ANCHOR: tenant_sites:COMM_site_create]
        tenant = self.get("/tenant-only", TENANT)
        self.assertEqual(tenant.status_code, 200)
        self.assertNotIn('href="/web/login"', tenant.text)
        main = self.get("/main-only", MAIN)
        self.assertEqual(main.status_code, 200)
        self.assertIn('href="/web/login"', main.text)

    # [@ANCHOR: tenant_sites:COMM_test_site_hides_foreign_layout]
    # Tests [@ANCHOR: tenant_sites_tenant_site_own_host_tenant_site_own_host]
    # Tests [@ANCHOR: tenant_sites_tenant_site_kept_module_tenant_site_kept_module]
    # Tests [@ANCHOR: tenant_sites_tenant_site_host_tenant_site_host]
    # Tests [@ANCHOR: tenant_sites_tenant_site_tenant_site]
    # Tests [@ANCHOR: tenant_sites_scoped_content_website_page]
    def test_a_tenant_site_gets_the_plain_layout_without_other_authors_additions(self):
        # Tests [@ANCHOR: tenant_sites:COMM_apply_public_layout]
        # Tests [@ANCHOR: tenant_sites:hide_foreign_layout_views]
        # Tests [@ANCHOR: tenant_sites:COMM_foreign_modules]
        # Tests [@ANCHOR: tenant_sites:COMM_foreign_layout_views]
        # Tests [@ANCHOR: tenant_sites:COMM_asset_addons]
        # Tests [@ANCHOR: tenant_sites:COMM_asset_related]
        # Tests [@ANCHOR: tenant_sites:COMM_is_tenant_website]
        env = self.env
        injector = env["ir.ui.view"].create(
            {
                "name": "test layout injector",
                "type": "qweb",
                "key": "tenant_sites.test_layout_injector",
                "inherit_id": env.ref("website.layout").id,
                "mode": "extension",
                "arch_db": '<data><xpath expr="//footer" position="inside"><p>FOREIGN-LAYOUT-MARKER</p></xpath></data>',
            }
        )
        env["ir.model.data"].create(
            {"module": "tenant_sites", "name": "test_layout_injector", "model": "ir.ui.view", "res_id": injector.id,
             "noupdate": True}
        )
        website = env["website"].create({"name": "Tenant Two", "domain": "https://two.tenant.example"})
        env["tenant.site"].create(
            {"name": "Two", "website_id": website.id, "host_ids": [(0, 0, {"name": "two.tenant.example"})]}
        )
        self._page("/two-only", "TWO-ONLY-CONTENT", website.id)
        main = self.get("/main-only", MAIN)
        self.assertIn("FOREIGN-LAYOUT-MARKER", main.text)
        two = self.get("/two-only", "two.tenant.example")
        self.assertEqual(two.status_code, 200)
        self.assertNotIn("FOREIGN-LAYOUT-MARKER", two.text)
        # The same goes for the scripts of other authors' modules: out of the tenant's bundles, in the main site's.
        csrf_script = "/edge_cache/static/src/js/edge_cache_csrf.js"
        assets = env["ir.asset"]
        main_files = {item[0] for item in assets._get_asset_paths("web.assets_frontend", {"website_id": self.main_website.id})}
        two_files = {item[0] for item in assets._get_asset_paths("web.assets_frontend", {"website_id": website.id})}
        self.assertIn(csrf_script, main_files)
        self.assertNotIn(csrf_script, two_files)
        self.assertTrue(any(path.startswith("/web/static/") for path in two_files))  # Odoo's own stay
        # A module listed as kept stays on every tenant.
        env["tenant.site.kept.module"].create({"name": "edge_cache"})
        kept_files = {item[0] for item in assets._get_asset_paths("web.assets_frontend", {"website_id": website.id})}
        self.assertIn(csrf_script, kept_files)
        # Repeating changes nothing.
        views_before = env["ir.ui.view"].search_count([("website_id", "=", website.id)], limit=100000)
        env["tenant.site"].search([("website_id", "=", website.id)])._apply_public_layout()
        self.assertEqual(env["ir.ui.view"].search_count([("website_id", "=", website.id)], limit=100000), views_before)

    # [@ANCHOR: tenant_sites:COMM_test_stock_modules_kept]
    def test_a_tenant_stylesheet_compiles_and_keeps_every_stock_module(self):
        # Tests [@ANCHOR: tenant_sites:COMM_foreign_modules]
        # Tests [@ANCHOR: tenant_sites:COMM_asset_addons]
        # Tests [@ANCHOR: tenant_sites:COMM_is_stock_module]
        # perens.com (a tenant) answered a CSS-error stub, 'Undefined variable: "$o-base-color-palette"':
        # html_editor, which defines that variable for website's primary_variables.scss, declares its
        # author as "odoo" (html_builder: "Odoo"), not "Odoo S.A.", so it was counted a foreign module and
        # left out of the tenant's bundles. A module that ships in Odoo's own addons directories is stock
        # whatever its manifest author says.
        env = self.env
        website = env["website"].create({"name": "Tenant Css", "domain": "https://css.tenant.example"})
        env["tenant.site"].create(
            {"name": "Css", "website_id": website.id, "host_ids": [(0, 0, {"name": "css.tenant.example"})]}
        )
        self._page("/css-only", "CSS-ONLY-CONTENT", website.id)
        # The production path: the page names its stylesheet, the browser fetches it from the tenant's host.
        page = self.get("/css-only", "css.tenant.example")
        self.assertEqual(page.status_code, 200)
        hrefs = re.findall(r'href="(/web/assets/[^"]+\.css)"', page.text)
        self.assertTrue(hrefs, "the tenant page links no /web/assets stylesheet")
        for href in hrefs:
            css = self.get(href, "css.tenant.example")
            self.assertEqual(css.status_code, 200, href)
            self.assertNotIn("Undefined variable", css.text, href)
            self.assertNotIn("Error:", css.text[:400], href)
            if "frontend" in href:
                self.assertIn(".o_cc1", css.text, href)  # website's colour-combination classes were compiled
        files = {item[0] for item in env["ir.asset"]._get_asset_paths("web.assets_frontend", {"website_id": website.id})}
        self.assertTrue(any(path.startswith("/html_editor/static/src/scss/") for path in files))
        foreign = env["tenant.site"]._foreign_module_names()
        for name in ("html_editor", "html_builder", "website", "web", "website_blog"):
            self.assertNotIn(name, foreign, name)
        # A module outside Odoo's addons directories stays foreign, whatever author it claims.
        self.assertIn("tenant_sites", foreign)
        self.assertTrue(env["tenant.site"]._is_stock_module("html_editor"))
        self.assertFalse(env["tenant.site"]._is_stock_module("tenant_sites"))
        self.assertFalse(env["tenant.site"]._is_stock_module("no_such_module_anywhere"))

    def test_a_tenant_host_is_read_only(self):
        for method in ("POST", "PUT", "DELETE", "PATCH"):
            for path in ("/", "/tenant-only", "/web/login", "/jsonrpc", "/website/form/res.partner",
                         "/web/dataset/call_kw"):
                response = self.url_open(
                    path, data={"a": "b"} if method == "POST" else None,
                    headers=dict(VIA_CLOUDFLARE, Host=TENANT), method=method, allow_redirects=False,
                )
                self.assertEqual(response.status_code, 404, (method, path))

    def test_public_assets_and_robots_still_work_on_a_tenant_host(self):
        self.assertEqual(self.get("/robots.txt", TENANT).status_code, 200)
        self.assertEqual(self.get("/sitemap.xml", TENANT).status_code, 200)
        self.assertEqual(self.get("/", TENANT).status_code, 200)
        self.assertEqual(self.get("/web/static/img/odoo-icon-ios.png", TENANT).status_code, 200)

    # [@ANCHOR: tenant_sites:COMM_test_search_own_content]
    def test_tenant_site_search_lists_only_its_own_pages_and_posts(self):
        # Tests [@ANCHOR: tenant_sites:COMM_search_own_content]
        # Odoo's "all" search also asks other modules (events, forum, products) whose records have no website.
        values = {"name": "Zzqxoutsider", "website_id": False, "is_published": True, "sale_ok": True}
        products = self.env["product.template"]
        if "is_ham_classified" in products._fields:  # with ham_classifieds installed the public sees only classifieds (the service user may create one unverified)
            values["is_ham_classified"] = True
            products = products.with_user(self.env["zero_sudo.security.utils"]._get_service_uid("ham_classifieds.user_classifieds_service"))
        products.create(values)
        main = self.get("/website/search?search=Zzqx", MAIN)
        self.assertIn("outsider", main.text)  # the product is searchable where nothing is clamped (the match itself is highlighted)
        for term, own, foreign in (("Zzqx", None, "outsider"),
                                   ("only", "tenant-only", "main-only"),
                                   ("page", None, "shared-page"),
                                   ("Post", self.tenant_post.website_url, self.shared_post.website_url)):
            response = self.get(f"/website/search?search={term}", TENANT)
            self.assertEqual(response.status_code, 200, term)
            if own:
                self.assertIn(own, response.text, term)
            self.assertNotIn(foreign, response.text, term)
        self.assertNotIn(self.main_post.website_url, self.get("/website/search?search=Post", TENANT).text)

    # [@ANCHOR: tenant_sites:test_tenant_sitemap_lists_only_own_urls]
    def test_tenant_sitemap_lists_only_own_urls(self):
        # Tests [@ANCHOR: tenant_sites:tenant_sitemap_own_urls]
        # Found 2026-11-25 on perens.com: its sitemap listed about 9,900 URLs of the main site (events, members, forum,
        # repeaters...) that answer 404 on that host.
        paths = self._sitemap_paths(TENANT)
        self.assertIn("/tenant-only", paths)
        self.assertNotIn("/main-only", paths)
        self.assertNotIn("/shared-page", paths)
        for path in paths:
            if path != "/tenant-only":
                self.assertTrue(utils.tenant_path_allowed(path), f"{path} is not served on a tenant host")
        main_paths = self._sitemap_paths(MAIN)
        self.assertIn("/shared-page", main_paths)
        self.assertNotIn("/tenant-only", main_paths)

    # [@ANCHOR: tenant_sites:test_tenant_sitemap_routing_map]
    def test_tenant_sitemap_builder_sees_only_tenant_routes(self):
        # Tests [@ANCHOR: tenant_sites:tenant_sitemap_routing_map]
        # Tests [@ANCHOR: tenant_sites:tenant_sitemap_rules]
        # perens.com's sitemap rebuild took 3 s because Odoo ran every module's URL generator and the result was
        # then filtered; the builder must not see those routes at all.
        ir_http = self.env["ir.http"]
        everything = {rule.rule for rule in ir_http.routing_map().iter_rules()}
        tenant = {rule.rule for rule in ir_http.with_context(tenant_sitemap=True).routing_map().iter_rules()}
        self.assertIn("/", tenant)
        self.assertTrue(tenant < everything)
        self.assertEqual({path for path in tenant if not utils.tenant_path_allowed(path)}, set())
        self.assertLess(len(tenant), len(everything) // 2)

    # [@ANCHOR: tenant_sites:test_rule_module_of_a_plain_function]
    def test_rule_module_of_a_plain_function(self):
        # Tests [@ANCHOR: tenant_sites:rule_module]
        # Tests [@ANCHOR: tenant_sites:tenant_sitemap_rules]
        # Gate round 276: a rule whose endpoint function is not an Odoo route wrapper (no `original_endpoint`) raised
        # AttributeError and made every tenant /sitemap.xml a 500.
        def plain_endpoint():
            return None

        rule = SimpleNamespace(rule="/", endpoint=functools.partial(plain_endpoint))
        self.assertEqual(_rule_module(rule), plain_endpoint.__module__)
        self.assertIsInstance(list(_tenant_rules(SimpleNamespace(iter_rules=lambda: [rule]))), list)  # does not raise

    def _sitemap_paths(self, host):
        response = self.get("/sitemap.xml", host)
        self.assertEqual(response.status_code, 200, host)
        return [urlsplit(loc).path for loc in re.findall(r"<loc>([^<]*)</loc>", response.text)]

    # [@ANCHOR: tenant_sites:COMM_test_classify]
    def test_forged_forwarded_host_is_rejected(self):
        # Tests [@ANCHOR: tenant_sites:COMM_classify]
        # Tests [@ANCHOR: tenant_sites:compute_kind]
        # Odoo's proxy_mode replaces Host by X-Forwarded-Host; the router uses the Host the client sent
        # and refuses a request where the two differ. (On the live site the cloudflare module also
        # drops the header from every request that carries Cloudflare's own headers.)
        with patch.dict(config.options, {"proxy_mode": True}):
            for host, forged in ((TENANT, MAIN), (MAIN, TENANT), ("nobody.example", MAIN)):
                response = self.url_open(
                    "/main-only", headers={"Host": host, "X-Forwarded-Host": forged}, allow_redirects=False
                )
                self.assertEqual(response.status_code, 400, (host, forged))
                self.assertNotIn("MAIN-ONLY-CONTENT", response.text)
            same = self.url_open(
                "/main-only", headers={"Host": MAIN, "X-Forwarded-Host": MAIN}, allow_redirects=False
            )
            self.assertEqual(same.status_code, 200)

    # [@ANCHOR: tenant_sites:COMM_test_serve_fallback]
    # [@ANCHOR: tenant_sites:COMM_test_serve_other]
    # [@ANCHOR: tenant_sites:COMM_test_plain_response]
    # [@ANCHOR: tenant_sites:COMM_test_post_dispatch]
    def test_unknown_hosts_get_an_uncached_404_with_no_cookie(self):
        # Tests [@ANCHOR: tenant_sites:COMM_serve_fallback]
        # Tests [@ANCHOR: tenant_sites:compute_kind]
        # Tests [@ANCHOR: tenant_sites:COMM_serve_other]
        # Tests [@ANCHOR: tenant_sites:COMM_plain_response]
        # Tests [@ANCHOR: tenant_sites:COMM_post_dispatch]
        for path in ("/", "/main-only", "/web/login", "/jsonrpc", "/websocket"):
            response = self.get(path, "nobody.example")
            self.assertEqual(response.status_code, 404, path)
            self.assertEqual(response.headers["Cache-Control"], "no-store")
            self.assertNotIn("Set-Cookie", response.headers)
            self.assertNotIn("MAIN-ONLY-CONTENT", response.text)

    def test_main_hostnames_and_member_custom_domains_are_served_as_before(self):
        self.assertEqual(self.get("/web/login", MAIN).status_code, 200)
        self.assertEqual(self.get("/web/login", f"relay.{MAIN}").status_code, 200)
        self.env["edge.routing.domain"].create(
            {"name": "member.example", "target_slug": slug_holder(self.env, "somebody")}
        )
        self.assertEqual(self.get("/web/login", "member.example").status_code, 200)

    def test_requests_for_a_host_that_is_not_a_domain_name_are_unchanged(self):
        # Daemons, the test harness and operators on loopback use localhost or an address.
        for host in LOOPBACK_STYLE_HOSTS:
            response = self.url_open("/web/login", headers={"Host": host}, allow_redirects=False)
            self.assertEqual(response.status_code, 200, host)
            self.assertIn("password", response.text.lower(), host)
        # With Cloudflare's headers too (cloudflared's own simulator does this), and a real domain name is
        # classified without them.
        self.assertEqual(self.get("/", "10.99.0.1").status_code, 200)
        direct = self.url_open("/web/login", headers={"Host": TENANT}, allow_redirects=False)
        self.assertEqual(direct.status_code, 404)

    def test_nothing_changes_until_main_hostnames_are_configured(self):
        self.env["tenant.site.own.host"].search([]).unlink()
        self.assertEqual(self.get("/main-only", "anything.example").status_code, 200)
        self.assertEqual(self.get("/main-only", TENANT).status_code, 404)

    # [@ANCHOR: tenant_sites:COMM_test_extra_kind]
    # [@ANCHOR: tenant_sites:COMM_test_public_route]
    def test_default_hooks_add_no_route_and_parking_adds_its_kind_only_for_parked_names(self):
        # Tests [@ANCHOR: tenant_sites:COMM_extra_kind]
        # Tests [@ANCHOR: tenant_sites:COMM_public_route]
        ir_http = self.env.registry["ir.http"]
        self.assertFalse(ir_http._tenant_public_route("unknown", "/x", "GET"))
        self.assertFalse(ir_http._tenant_public_route("unknown", "/__parking/inquiry", "GET"))
        self.env["parking.domain"].create({"name": "parked-by-test.example"})
        parked = self.get("/", "parked-by-test.example")
        self.assertEqual(parked.status_code, 200)
        self.assertNotIn("MAIN-ONLY-CONTENT", parked.text)
        self.assertEqual(self.get("/", "not-parked.example").status_code, 404)
