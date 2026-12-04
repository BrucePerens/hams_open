# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile requests to every user_websites route (owner site, public site, blog, privacy, API), as an anonymous caller and as
portal members: NUL, huge values, junk ids and slugs, wrong types, wrong methods. No answer may be a 5xx or carry a traceback,
and a member must never read another member's draft."""
import odoo.http
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

SEGMENTS = ("9" * 400, "0", "-1", "..", "%2e%2e", "..%2f..%2fetc%2fpasswd", "%FF", "%E2%80%AE", "x" * 4000, "%25",
            "1e999", "OWNERONE", "ownerone.", "ownerone%20", "_")
SECRET = "uwfuzz-draft-secret-marker"
JUNK_VALUES = ("", "\x00", "a\x00b", "x" * 100000, "9" * 400, "-1", "<script>alert(1)</script>", "{}", "[]", "null", "../../x", "‮", "é" * 5000)
FIELDS = ("title", "page_slug", "content", "page_id", "is_published", "publish", "name", "description", "email", "reason", "post_id", "blog_id",
          "tag_ids", "subscribe", "csrf_token", "kind", "reply", "choice")


@tagged("post_install", "-at_install", "user_websites")
class TestHostileUserWebsitesRoutes(HamsHttpCase):
    # Tests [@ANCHOR: user_websites:COMM_owner_site_dashboard]
    # Tests [@ANCHOR: user_websites:COMM_owner_page_save]
    # Tests [@ANCHOR: user_websites:COMM_owner_image_upload]
    # Tests [@ANCHOR: user_websites:COMM_privacy_export]

    def setUp(self):
        super().setUp()
        portal = self.env.ref("base.group_portal").id
        uw_user = self.env.ref("user_websites.group_user_websites_user").id
        self.owner, self.other = self.env["res.users"].create(
            [{"name": login.title(), "login": login, "email": f"{login}@example.com", "website_slug": login,
              "group_ids": [(6, 0, [portal, uw_user])]} for login in ("ownerone", "ownertwo")]
        )
        self.draft = self.env["website.page"].create(
            {"url": "/ownerone/secret", "name": "Secret draft", "type": "qweb", "owner_user_id": self.owner.id, "website_published": False,
             "arch": '<t name="S" t-name="user_websites.page_ownerone_secret"><t t-call="user_websites.template_default_home">'
                     f'<div id="wrap" class="oe_structure"><p>{SECRET}</p></div></t></t>'}
        )
        blog = self.env["blog.blog"].create({"name": "Fuzz blog", "owner_user_id": self.owner.id})
        self.post = self.env["blog.post"].create({"name": "Fuzz draft", "blog_id": blog.id, "owner_user_id": self.owner.id, "is_published": False,
                                                  "content": f"<p>{SECRET}</p>"})
        self.env.flush_all()

    def _check(self, response, label, leaker):
        self.assertLess(response.status_code, 500, f"{label} answered {response.status_code}")
        self.assertNotIn("Traceback", response.text, label)
        if leaker:
            self.assertNotIn(SECRET, response.text, f"{label} leaked a draft")

    def _each_caller(self):
        for login in (None, "ownertwo"):
            if login:
                self.authenticate(login, login)
            else:
                self.authenticate(None, None)
            yield login

    def _get_paths(self, segment):
        return (
            f"/my/site/{segment}", f"/my/site/ownerone/page/{segment}", f"/my/site/{segment}/page/new", f"/{segment}/blog", f"/{segment}/blog/feed",
            f"/{segment}/blog/page/{segment}", f"/{segment}/blog/{segment}", f"/{segment}", f"/{segment}/home", f"/blog_post/edit/{segment}",
            f"/community/page/{segment}", f"/website/unsubscribe/{segment}/{segment}/{segment}/{segment}/{segment}", f"/{segment}/subscribe",
        )

    def _post_paths(self, segment):
        return (
            f"/my/site/{segment}/page/save", f"/my/site/ownerone/page/{segment}/publish", f"/my/site/ownerone/post/{segment}/publish",
            f"/my/site/ownerone/page/{segment}/delete", f"/my/site/ownerone/post/{segment}/delete", f"/my/site/ownerone/{segment}/1/delete",
            f"/my/site/ownerone/page/{segment}/restore", f"/my/site/{segment}/image", f"/{segment}/create_site", f"/{segment}/create_blog",
            f"/{segment}/create_blog_post", f"/blog_post/edit/submit/{segment}", f"/{segment}/subscribe",
        )

    def test_hostile_path_segments_on_every_get_route(self):
        for login in self._each_caller():
            for segment in SEGMENTS:
                for path in self._get_paths(segment):
                    with self.subTest(login=login, path=path[:70]):
                        self._check(self.url_open(path, allow_redirects=False, timeout=60), f"GET {path[:70]} as {login}", True)

    def test_fixed_get_routes_with_hostile_query_strings(self):
        for login in self._each_caller():
            for path in ("/my/site", "/my/site/ownerone", "/my/privacy", "/my/privacy/export", "/user-websites/documentation", "/community",
                         "/privacy/erasing", "/privacy/erased", "/api/v1/user_websites/pending_reports", "/api/v1/user_websites/domains",
                         "/ownerone", "/ownerone/blog", "/ownerone/secret", f"/blog_post/edit/{self.post.id}", "/my/site/ownerone/page/new"):
                for query in ("?error=%00", "?saved=" + "x" * 5000, "?page=" + "9" * 400, "?page=-1&search=%00", "?a=1&a=2&a[]=3", "?%00=1", "?limit=" + "9" * 400):
                    with self.subTest(login=login, path=path, query=query[:20]):
                        self._check(self.url_open(path + query, allow_redirects=False, timeout=60), f"GET {path}{query[:20]} as {login}", True)

    def test_post_routes_with_hostile_fields_and_no_valid_csrf(self):
        for login in self._each_caller():
            token = odoo.http.Request.csrf_token(self)
            for segment in ("ownerone", "9" * 400, "x" * 3000):
                for path in self._post_paths(segment):
                    for value in JUNK_VALUES:
                        for csrf in ({}, {"csrf_token": token}):
                            data = {**{field: value for field in FIELDS if field != "csrf_token"}, **csrf}
                            with self.subTest(login=login, path=path[:60], value=value[:10], csrf=bool(csrf)):
                                self._check(self.url_open(path, data=data, method="POST", allow_redirects=False, timeout=60),
                                            f"POST {path[:60]} as {login}", True)
        self.draft.invalidate_recordset()
        self.assertTrue(self.draft.exists())
        self.assertTrue(self.post.exists())

    def test_wrong_methods_and_raw_bodies_on_every_route(self):
        paths = ("/my/site", "/my/site/ownerone", "/my/site/ownerone/page/save", "/my/site/ownerone/image", "/ownerone/subscribe", "/ownerone/create_site",
                 "/website/submit_appeal", "/my/privacy/export.zip", "/my/privacy/delete_content", "/api/v1/user_websites/domains", "/api/v1/user_websites/pending_reports")
        bodies = (b"", b"\x00" * 2000, b"{", b"[" * 50000, b"--x\r\n\r\n", b"\xff\xfe")
        for login in self._each_caller():
            for path in paths:
                for method in ("GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"):
                    for content_type in ("application/json", "multipart/form-data; boundary=x"):
                        for body in bodies[1:]:
                            with self.subTest(login=login, path=path, method=method, ct=content_type):
                                response = self.url_open(path, data=body, method=method, headers={"Content-Type": content_type}, allow_redirects=False, timeout=60)
                                self._check(response, f"{method} {path} {content_type} as {login}", True)

    def test_the_image_upload_survives_hostile_files(self):
        self.authenticate("ownerone", "ownerone")
        token = odoo.http.Request.csrf_token(self)
        for name, body in (("a.png", b"\x00" * 100), ("x\x00.png", b"\x89PNG\r\n\x1a\n" + b"\x00" * 100), ("../../a.png", b"GIF89a" + b"\xff" * 5000),
                           ("a.svg", b"<svg onload=alert(1)>"), ("b" * 5000 + ".webp", b"RIFF\x00\x00\x00\x00WEBP"), ("", b"")):
            for extra in ({}, {"json_reply": "1"}):
                with self.subTest(name=name[:12], extra=extra):
                    response = self.url_open("/my/site/ownerone/image", data={"csrf_token": token, **extra}, files={"ufile": (name, body)},
                                             method="POST", allow_redirects=False, timeout=60)
                    self._check(response, f"image upload {name[:12]}", False)

    def test_privacy_delete_with_junk_choices_never_errors(self):
        # A throwaway member: the erasure really runs, so it is the last request of the test.
        self.authenticate("ownertwo", "ownertwo")
        token = odoo.http.Request.csrf_token(self)
        response = self.url_open("/my/privacy/delete_content", data={"csrf_token": token, "\x00": "\x00", "keep_logbook": "x" * 10000, "a[]": "1", "a[b]": "2"},
                                 method="POST", allow_redirects=False, timeout=120)
        self._check(response, "delete_content", False)
