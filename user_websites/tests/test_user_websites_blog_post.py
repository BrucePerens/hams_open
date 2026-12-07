# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import odoo.tests
from odoo.tests import tagged
import logging
import urllib.error
import uuid

from odoo import fields

_logger = logging.getLogger(__name__)


@tagged("post_install", "-at_install")
class TestBlogPostOwnership(odoo.tests.common.HttpCase):
    def setUp(self):
        super(TestBlogPostOwnership, self).setUp()

        main_website = self.env["website"].get_current_website()
        if not main_website:
            main_website = self.env["website"].search([], limit=1)

        unique_id = str(uuid.uuid4())[:8]
        self.user_a = self.env["res.users"].create(
            {
                "name": f"User A {unique_id}",
                "login": f"usera_{unique_id}",
                "password": "usera",
                "email": f"usera_{unique_id}@example.com",
                "website_slug": f"usera_{unique_id}",
                "group_ids": [
                    (
                        6,
                        0,
                        [
                            self.env.ref("base.group_portal").id,
                            self.env.ref("user_websites.group_user_websites_user").id,
                        ],
                    )
                ],
            }
        )

        self.user_b = self.env["res.users"].create(
            {
                "name": f"User B {unique_id}",
                "login": f"userb_{unique_id}",
                "password": "userb",
                "email": f"userb_{unique_id}@example.com",
                "website_slug": f"userb_{unique_id}",
                "group_ids": [
                    (
                        6,
                        0,
                        [
                            self.env.ref("base.group_portal").id,
                            self.env.ref("user_websites.group_user_websites_user").id,
                        ],
                    )
                ],
            }
        )

        self.blog = self.env["blog.blog"].create(
            {
                "name": f"{self.user_a.name}'s Blog",
                "website_id": main_website.id,
                "owner_user_id": self.user_a.id,
            }
        )

        self.post_a = self.env["blog.post"].create(
            {
                "name": "User A Post",
                "blog_id": self.blog.id,
                "is_published": True,
                "website_id": main_website.id,
                "owner_user_id": self.user_a.id,
            }
        )

    def test_01_user_blog_route_isolation(self):
        url_a = f"/{self.user_a.website_slug}/blog"
        response = self.url_open(url_a)

        self.assertEqual(response.status_code, 200)
        self.assertIn(
            b"User A Post", response.content, "User A's blog should show User A's post"
        )

    def test_02_user_b_cannot_claim_user_a_post(self):
        url_b = f"/{self.user_b.website_slug}/blog"
        response = self.url_open(url_b)

        self.assertEqual(response.status_code, 200)
        self.assertNotIn(
            b"User A Post",
            response.content,
            "User B's blog should NOT show User A's post",
        )

    def test_03_report_button_visibility(self):
        url_a_blog = f"/{self.user_a.website_slug}/blog"
        report_button_text = b"Report Violation"

        self.authenticate(self.user_a.login, self.user_a.login)
        response = self.url_open(url_a_blog)
        if response.status_code == 404:
            _logger.error(f"TEST 03 404 RESPONSE: {response.text[:500]}")
        self.assertEqual(response.status_code, 200)

        self.assertNotIn(
            report_button_text,
            response.content,
            "Content owner (User A) should NOT see the 'Report Violation' button on their own blog.",
        )

        self.authenticate(self.user_b.login, self.user_b.login)
        response = self.url_open(url_a_blog)
        self.assertEqual(response.status_code, 200)
        self.assertIn(
            report_button_text,
            response.content,
            "Visitor (User B) SHOULD see the 'Report Violation' button on User A's blog.",
        )

    def test_04_public_cannot_create_blog(self):
        # Tests [@ANCHOR: user_websites:COMM_create_blog]
        self.authenticate(None, None)
        create_url = f"/{self.user_a.website_slug}/create_blog"

        try:
            self.url_open(
                create_url,
                data={"csrf_token": odoo.http.Request.csrf_token(self)},
                method="POST",
            )
        except urllib.error.HTTPError as e:
            _logger.info("Expected error on public blog creation: %s", e)

        public_created_post = self.env["blog.post"].search(
            [
                ("owner_user_id", "=", self.user_a.id),
                ("name", "=", "Welcome to my Blog"),
            ]
        )
        self.assertFalse(
            public_created_post,
            "Public user should not be able to trigger blog creation",
        )

    # Tests [@ANCHOR: user_websites_owner_site_user_websites_owner_controller]
    def test_05_owner_can_create_blog_post(self):
        # Tests [@ANCHOR: user_websites:COMM_create_blog_post]
        # blog_index's own template must offer a way to add a
        # post to an existing, empty blog, even for the owner (see create_blog_post()'s own
        # comment). self.blog/self.post_a already exist for user_a from setUp, so this proves the
        # route works for an owner who already has content too, not just a first-post case.
        self.authenticate(self.user_a.login, self.user_a.login)
        before_count = self.env["blog.post"].search_count([("blog_id", "=", self.blog.id)])

        response = self.url_open(
            f"/{self.user_a.website_slug}/create_blog_post",
            data={"csrf_token": odoo.http.Request.csrf_token(self)},
            method="POST",
        )
        self.assertEqual(response.status_code, 200)

        new_posts = self.env["blog.post"].search(
            [("blog_id", "=", self.blog.id), ("name", "=", "New Post")]
        )
        self.assertTrue(new_posts, "create_blog_post() should have created a new post in the owner's own blog.")
        self.assertEqual(new_posts.owner_user_id.id, self.user_a.id)
        self.assertEqual(
            new_posts.author_id.id,
            self.user_a.partner_id.id,
            "The byline should credit the real owner, not website_blog's own default "
            "(self.env.user.partner_id -- the elevated service account this create() runs as).",
        )
        self.assertEqual(
            self.env["blog.post"].search_count([("blog_id", "=", self.blog.id)]),
            before_count + 1,
        )
        # This redirect must not go straight into website_blog's own
        # generic post-view route, which relies on a generic website-builder editor toolbar that
        # never actually renders for this module's real target user (see
        # blog_post_edit()'s own comment, controllers/main.py). It now redirects into this
        # module's own dedicated, ownership-scoped edit form, so the owner lands
        # somewhere they can actually title, write and publish the post they just created.
        self.assertTrue(
            response.url.rstrip("/").endswith(f"/blog_post/edit/{new_posts.id}"),
            f"Expected the final URL to resolve to the new post's own edit form, got: {response.url}",
        )
        self.assertIn(b"Edit Blog Post", response.content)

    def test_06_non_owner_cannot_create_blog_post_on_someone_elses_slug(self):
        # Tests [@ANCHOR: user_websites:COMM_create_blog_post]
        self.authenticate(self.user_b.login, self.user_b.login)
        before_count = self.env["blog.post"].search_count([("blog_id", "=", self.blog.id)])

        try:
            self.url_open(
                f"/{self.user_a.website_slug}/create_blog_post",
                data={"csrf_token": odoo.http.Request.csrf_token(self)},
                method="POST",
            )
        except urllib.error.HTTPError as e:
            _logger.info("Expected error on cross-account blog post creation: %s", e)

        self.assertEqual(
            self.env["blog.post"].search_count([("blog_id", "=", self.blog.id)]),
            before_count,
            "User B must not be able to create a post in User A's blog via User A's own slug.",
        )

    def test_07_owner_can_edit_own_blog_post(self):
        # [@ANCHOR: test_owner_can_edit_own_blog_post]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]

        # Tests [@ANCHOR: user_websites:UX_BLOG_POST_EDIT_FORM]
        """A real, dedicated edit form the owner can reach without the generic website-builder
        editor toolbar (which never renders for this persona)."""
        self.authenticate(self.user_a.login, self.user_a.login)

        get_response = self.url_open(f"/blog_post/edit/{self.post_a.id}")
        self.assertEqual(get_response.status_code, 200)
        self.assertIn(b"User A Post", get_response.content)

        post_response = self.url_open(
            f"/blog_post/edit/submit/{self.post_a.id}",
            data={
                "csrf_token": odoo.http.Request.csrf_token(self),
                "name": "User A Post, Retitled",
                "content": "<p>Real body content the owner just wrote.</p>",
                "is_published": "on",
            },
            method="POST",
        )
        self.assertEqual(post_response.status_code, 200)

        self.post_a.invalidate_recordset()
        self.assertEqual(self.post_a.name, "User A Post, Retitled")
        self.assertIn("Real body content", self.post_a.content or "")
        self.assertTrue(self.post_a.is_published)
        self.assertTrue(
            post_response.url.rstrip("/").endswith(f"-{self.post_a.id}"),
            f"Expected the final URL to land on the published post itself, got: {post_response.url}",
        )

    def test_08_non_owner_cannot_edit_someone_elses_blog_post(self):
        # [@ANCHOR: test_blog_post_edit_denied_for_non_owner]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]

        # Tests [@ANCHOR: user_websites:COMM_get_own_blog_post_for_edit]
        self.authenticate(self.user_b.login, self.user_b.login)
        original_name = self.post_a.name

        get_response = self.url_open(f"/blog_post/edit/{self.post_a.id}")
        self.assertEqual(get_response.status_code, 200)
        self.assertNotIn(b"blog_post_edit_form", get_response.content)

        self.url_open(
            f"/blog_post/edit/submit/{self.post_a.id}",
            data={
                "csrf_token": odoo.http.Request.csrf_token(self),
                "name": "Hijacked Title",
                "content": "hijacked",
                "is_published": "on",
            },
            method="POST",
        )

        self.post_a.invalidate_recordset()
        self.assertEqual(
            self.post_a.name,
            original_name,
            "User B must not be able to edit User A's blog post.",
        )

    def test_08a_a_deleted_post_cannot_be_edited_or_published(self):
        # Tests [@ANCHOR: user_websites:COMM_get_own_blog_post_for_edit]
        self.post_a.write({"is_published": False, "active": False, "deleted_by_owner": fields.Datetime.now()})
        self.env.flush_all()
        name = self.post_a.name
        self.authenticate(self.user_a.login, self.user_a.login)
        self.url_open(
            f"/blog_post/edit/submit/{self.post_a.id}",
            data={
                "csrf_token": odoo.http.Request.csrf_token(self),
                "name": "Edited While Deleted",
                "content": "x",
                "is_published": "on",
            },
            method="POST",
        )
        post = self.env["blog.post"].with_context(active_test=False).browse(self.post_a.id)
        post.invalidate_recordset()
        self.assertEqual(post.name, name)
        self.assertFalse(post.is_published)

    def test_09_group_member_can_edit_group_owned_blog_post(self):
        # [@ANCHOR: test_blog_post_edit_denied_for_non_member]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]

        # Tests [@ANCHOR: user_websites:COMM_get_own_blog_post_for_edit]
        """A group blog post's edit access follows group membership, not just owner_user_id --
        the same two facts blog_post.py's own check_access() already enforces for write()."""
        unique_id = str(uuid.uuid4())[:8]
        website = self.env["website"].get_current_website() or self.env["website"].search(
            [], limit=1
        )
        group = self.env["user.websites.group"].create(
            {"name": f"Edit Test Group {unique_id}", "website_slug": f"edit-grp-{unique_id}"}
        )
        member = self.env["res.users"].create(
            {
                "name": f"Group Member {unique_id}",
                "login": f"groupmember_{unique_id}",
                "password": "groupmember",
                "email": f"groupmember_{unique_id}@example.com",
                "website_slug": f"groupmember_{unique_id}",
                "group_ids": [
                    (
                        6,
                        0,
                        [
                            self.env.ref("base.group_portal").id,
                            self.env.ref("user_websites.group_user_websites_user").id,
                        ],
                    )
                ],
            }
        )
        group.write({"member_ids": [(4, member.id)]})
        group_blog = self.env["blog.blog"].create(
            {
                "name": f"{group.name}'s Blog",
                "website_id": website.id,
                "user_websites_group_id": group.id,
            }
        )
        group_post = self.env["blog.post"].create(
            {
                "name": "Group Post",
                "blog_id": group_blog.id,
                "website_id": website.id,
                "user_websites_group_id": group.id,
                "author_id": member.partner_id.id,
            }
        )

        self.authenticate(member.login, "groupmember")
        get_response = self.url_open(f"/blog_post/edit/{group_post.id}")
        self.assertEqual(get_response.status_code, 200)
        self.assertIn(b"Group Post", get_response.content)

        self.url_open(
            f"/blog_post/edit/submit/{group_post.id}",
            data={
                "csrf_token": odoo.http.Request.csrf_token(self),
                "name": "Group Post, Edited By Member",
                "content": "member-written body",
                "is_published": "on",
            },
            method="POST",
        )
        group_post.invalidate_recordset()
        self.assertEqual(group_post.name, "Group Post, Edited By Member")
        self.assertTrue(group_post.is_published)

        # A non-member must not be able to reach it.
        self.authenticate(self.user_b.login, self.user_b.login)
        self.url_open(
            f"/blog_post/edit/submit/{group_post.id}",
            data={
                "csrf_token": odoo.http.Request.csrf_token(self),
                "name": "Non-Member Hijack",
                "content": "hijacked",
                "is_published": "on",
            },
            method="POST",
        )
        group_post.invalidate_recordset()
        self.assertEqual(
            group_post.name,
            "Group Post, Edited By Member",
            "A non-member of the owning group must not be able to edit its post.",
        )

    def test_10_blog_post_edit_submit_sanitizes_content(self):
        # [@ANCHOR: test_blog_post_edit_submit_sanitizes_content]

        # Tests [@ANCHOR: user_websites:COMM_blog_post_edit_submit]
        """blog.post's own "content" field is sanitize=False (stock website_blog, kept that
        way so the generic website-builder snippet editor can write rich markup) -- a raw
        <script> submitted through this route's plain <textarea> must still never reach a
        published post's own content unsanitized, or it would be real, persistent stored XSS
        against every visitor of this post, not just the owner who wrote it."""
        self.authenticate(self.user_a.login, self.user_a.login)

        self.url_open(
            f"/blog_post/edit/submit/{self.post_a.id}",
            data={
                "csrf_token": odoo.http.Request.csrf_token(self),
                "name": "User A Post",
                "content": "<p>Safe text</p><script>alert('xss')</script>",
                "is_published": "on",
            },
            method="POST",
        )

        self.post_a.invalidate_recordset()
        self.assertIn("Safe text", self.post_a.content or "")
        self.assertNotIn("<script", self.post_a.content or "")
        self.assertNotIn("alert(", self.post_a.content or "")

    def test_10a_blog_post_save_error_keeps_what_was_typed(self):
        # [@ANCHOR: test_blog_post_save_error_keeps_what_was_typed]
        # Tests [@ANCHOR: user_websites:fn_main_render_blog_post_editor]
        # QA pass 2: a refused save went back to the stored post and the member's edits were lost; a title of
        # 100,000 characters or only spaces was accepted.
        self.authenticate(self.user_a.login, self.user_a.login)
        before = self.post_a.name
        for name, content, needle in (
            ("", "<p>Words I typed once</p>", "Please give the post a title"),
            ("   ", "<p>Words I typed twice</p>", "Please give the post a title"),
            ("T" * 121, "<p>Words I typed thrice</p>", "Please give the post a title"),
            ("Fine title", "<p>" + "a" * 210000 + "</p>", "too long"),
        ):
            response = self.url_open(
                f"/blog_post/edit/submit/{self.post_a.id}",
                data={"csrf_token": odoo.http.Request.csrf_token(self), "name": name, "content": content},
                method="POST",
            )
            self.assertEqual(response.status_code, 400, name[:10])
            self.assertIn(needle, response.text)
            if len(content) < 1000:
                self.assertIn(content[3:-4], response.text)
        self.post_a.invalidate_recordset()
        self.assertEqual(self.post_a.name, before)

    def test_10b_blog_post_edit_submit_keeps_safe_svg_and_strips_unsafe_svg(self):
        # Tests [@ANCHOR: test_svg_allowlist_sanitizer_fields]
        # Tests [@ANCHOR: zero_sudo:svg_allowlist_sanitizer]
        """blog.post.content is sanitize=False, so the only sanitizing is this route's own
        html_sanitize(); with zero_sudo's SVG allowlist a schematic written in the textarea
        keeps its shapes while a hostile one loses every active part."""
        self.authenticate(self.user_a.login, self.user_a.login)
        safe = (
            "<svg viewBox='0 0 40 20'><rect id='box' width='30' height='10'"
            " stroke='currentColor'/><text x='2' y='8'>10k</text></svg>"
        )
        hostile = (
            "<svg viewBox='0 0 40 20' onload='window.__xss=1'><script>window.__xss=1</script>"
            "<rect id='box2' width='3' height='3'/><a href='javascript:window.__xss=1'>"
            "<text>x</text></a><use href='data:image/svg+xml,x'/></svg>"
        )
        for content, ident in ((safe, "box"), (hostile, "box2")):
            self.url_open(
                f"/blog_post/edit/submit/{self.post_a.id}",
                data={
                    "csrf_token": odoo.http.Request.csrf_token(self),
                    "name": "User A Post",
                    "content": content,
                    "is_published": "on",
                },
                method="POST",
            )
            self.post_a.invalidate_recordset()
            stored = self.post_a.content or ""
            self.assertIn("<svg", stored)
            self.assertIn(f'id="{ident}"', stored)
            for gone in ("<script", "onload", "javascript:", "<use", "<a ", "data:"):
                self.assertNotIn(gone, stored)
        self.assertIn("viewBox=", stored)
