# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""A member's blog is at /<callsign>/blog and its posts at /<callsign>/blog/<post-slug>.

Requirement: "the blog slug must be /<callsign>/blog". A blog named "Bruce Perens
(K6BP)'s Blog" had the address Odoo's /blog/<that name, slugged>-<id>.
"""
import re

import odoo.http
from odoo.tests import tagged

from odoo.addons.user_websites.controllers import blog_urls, main as site_main
from odoo.addons.user_websites.models import website as website_model
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestUserBlogUrls(HamsHttpCase):
    # [@ANCHOR: test_user_blog_urls_use_the_callsign]

    def setUp(self):
        super().setUp()
        groups = [
            self.env.ref("base.group_portal").id,
            self.env.ref("user_websites.group_user_websites_user").id,
        ]
        self.owner, self.other = self.env["res.users"].create(
            [
                {
                    "name": login.title(),
                    "login": login,
                    "password": login,
                    "email": f"{login}@example.com",
                    "website_slug": login,
                    "group_ids": [(6, 0, groups)],
                }
                for login in ("burlowner", "burlother")
            ]
        )
        self.blog = self.env["blog.blog"].create(
            {"name": "Burlowner (K6BP)'s Blog", "owner_user_id": self.owner.id}
        )
        self.post = self.env["blog.post"].create(
            {
                "name": "Dipole Notes",
                "blog_id": self.blog.id,
                "owner_user_id": self.owner.id,
                "is_published": True,
                "content": "<p>Body text</p>",
            }
        )
        self.draft = self.env["blog.post"].create(
            {
                "name": "Unfinished Draft",
                "blog_id": self.blog.id,
                "owner_user_id": self.owner.id,
                "is_published": False,
                "content": "<p>Draft text</p>",
            }
        )
        self.env.flush_all()
        self.post_slug = self.env["ir.http"]._slug(self.post)
        self.blog_slug = self.env["ir.http"]._slug(self.blog)

    def _location(self, response):
        return response.headers["Location"].replace(self.base_url(), "")

    def test_01_addresses_are_built_from_the_callsign(self):
        # Tests [@ANCHOR: user_websites:blog_post_website_url]
        # Tests [@ANCHOR: user_websites:blog_blog_site_path]
        # Tests [@ANCHOR: user_websites:fn_mixin_user_site_slugs]
        self.assertEqual(self.blog.site_path, "/burlowner/blog")
        self.assertEqual(self.post.website_url, f"/burlowner/blog/{self.post_slug}")
        self.assertRegex(self.post_slug, r"^dipole-notes-\d+$")
        self.assertNotIn("'", self.post.website_url)
        self.assertNotIn("-s-blog", self.post.website_url)

    # Tests [@ANCHOR: user_websites_blog_urls_site_blog_url]
    def test_02_post_is_served_at_the_callsign_address(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_owner]
        # Tests [@ANCHOR: user_websites:COMM_user_blog_post]
        response = self.url_open(self.post.website_url, allow_redirects=False)
        self.assertEqual(response.status_code, 200)
        self.assertIn("Dipole Notes", response.text)
        self.assertIn("Body text", response.text)

    def test_03_other_spellings_redirect_to_the_one_address(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_post]
        old_title = self.url_open(f"/burlowner/blog/old-title-{self.post.id}", allow_redirects=False)
        self.assertEqual(old_title.status_code, 301)
        self.assertEqual(self._location(old_title), self.post.website_url)
        upper = self.url_open(f"/BURLOWNER/blog/{self.post_slug}", allow_redirects=False)
        self.assertEqual(upper.status_code, 301)
        self.assertEqual(self._location(upper), self.post.website_url)

    def test_03a_the_redirect_keeps_the_query_string(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_post]
        response = self.url_open(f"/burlowner/blog/old-title-{self.post.id}?utm_source=x&a=1", allow_redirects=False)
        self.assertEqual(response.status_code, 301)
        self.assertEqual(self._location(response), f"{self.post.website_url}?utm_source=x&a=1")

    # Tests [@ANCHOR: user_websites_blog_urls_user_blog_pages]
    def test_04_a_post_is_only_found_under_its_own_site(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_owner]
        # Tests [@ANCHOR: user_websites:COMM_user_blog_post]
        self.assertEqual(self.url_open(f"/burlother/blog/{self.post_slug}").status_code, 404)
        self.assertEqual(self.url_open("/burlowner/blog/no-such-post").status_code, 404)
        self.assertEqual(self.url_open("/burlowner/blog/999999999").status_code, 404)

    def test_05_a_draft_is_the_owners_alone(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_post]
        self.assertEqual(self.url_open(self.draft.website_url).status_code, 404)
        self.authenticate("burlother", "burlother")
        self.assertEqual(self.url_open(self.draft.website_url).status_code, 404)
        self.authenticate("burlowner", "burlowner")
        self.assertEqual(self.url_open(self.draft.website_url).status_code, 200)

    def test_06_stock_addresses_of_a_member_blog_are_permanent_redirects(self):
        # Tests [@ANCHOR: user_websites:COMM_owned_blog_path]
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_feed_redirect]
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_post_redirect]
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_redirects]
        expected = {
            f"/blog/{self.blog_slug}": "/burlowner/blog",
            f"/blog/{self.blog_slug}/page/2": "/burlowner/blog/page/2",
            f"/blog/{self.blog_slug}/feed": "/burlowner/blog/feed",
            f"/blog/{self.blog_slug}/{self.post_slug}": self.post.website_url,
        }
        for old, new in expected.items():
            response = self.url_open(old, allow_redirects=False)
            self.assertEqual(response.status_code, 301, old)
            self.assertEqual(self._location(response), new, old)

    def test_06a_a_non_numeric_page_parameter_redirects_instead_of_failing(self):
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_redirects]
        response = self.url_open(f"/blog/{self.blog_slug}?page=abc", allow_redirects=False)
        self.assertEqual(response.status_code, 301)
        self.assertEqual(self._location(response), "/burlowner/blog")

    def test_06b_the_old_post_edit_style_address_ends_at_the_callsign_address(self):
        # Tests [@ANCHOR: user_websites:COMM_stock_old_blog_post_redirect]
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_redirects]
        # Odoo first corrects the slugs in /blog/<id>/post/<id> (a 301 of its own), then ours follows.
        response = self.url_open(f"/blog/{self.blog.id}/post/{self.post.id}")
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.url.replace(self.base_url(), ""), self.post.website_url)
        self.assertTrue(response.history)
        self.assertEqual({hop.status_code for hop in response.history}, {301})

    def test_07_the_blog_index_and_owner_links_use_the_callsign(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_index]
        html = self.url_open("/burlowner/blog").text
        self.assertIn(f'href="{self.post.website_url}"', html)
        self.assertNotIn("/blog/%d/post/" % self.blog.id, html)
        self.authenticate("burlowner", "burlowner")
        dashboard = self.url_open("/my/site/burlowner").text
        self.assertIn(f'href="{self.post.website_url}"', dashboard)

    def test_08_atom_feed_lists_published_posts_at_their_address(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_feed]
        response = self.url_open("/burlowner/blog/feed")
        self.assertEqual(response.status_code, 200)
        self.assertIn("application/atom+xml", response.headers["Content-Type"])
        self.assertIn(f"/burlowner/blog/{self.post_slug}", response.text)
        self.assertNotIn("Unfinished Draft", response.text)
        self.assertEqual(self.url_open("/burlother/blog/feed").status_code, 404)

    def test_08b_the_feed_limit_is_clamped_and_a_junk_limit_falls_back_to_fifteen(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_feed]
        for title in ("Second Post", "Third Post"):
            self.env["blog.post"].create(
                {"name": title, "blog_id": self.blog.id, "owner_user_id": self.owner.id, "is_published": True, "content": "<p>x</p>"}
            )
        self.env.flush_all()

        def entries(limit):
            return self.url_open(f"/burlowner/blog/feed?limit={limit}").text.count("<entry")

        self.assertEqual(entries(1), 1)
        self.assertEqual(entries(0), 1, "a limit below one is raised to one")
        self.assertEqual(entries(-5), 1)
        self.assertEqual(entries("abc"), 3, "a non-number gives the default of 15, which shows all three posts")
        self.safe_patch_object(blog_urls, "FEED_POSTS_MAX", 2)
        self.assertEqual(entries(999), 2, "a limit over the maximum is cut to the maximum")

    def test_09_post_page_links_stay_on_the_callsign_address(self):
        # Tests [@ANCHOR: user_websites:COMM_site_blog_url_init]
        # Tests [@ANCHOR: user_websites:COMM_site_blog_url_call]
        # [@ANCHOR: COMM_test_user_blog_urls_use_the_callsign]
        # Tests [@ANCHOR: user_websites:COMM_user_blog_post]
        second = self.env["blog.post"].create(
            {
                "name": "Second Post",
                "blog_id": self.blog.id,
                "owner_user_id": self.owner.id,
                "is_published": True,
                "content": "<p>More</p>",
            }
        )
        self.env.flush_all()
        html = self.url_open(self.post.website_url).text
        self.assertIn(second.website_url, html, "the read-next link")
        stock_links = re.findall(r'(?:href|data-url)="(/blog/[a-z0-9-]*-[0-9]+[^"]*)"', html)
        self.assertEqual([], stock_links, "no link may point at a stock blog address")

    def test_10_sitemap_lists_the_callsign_addresses_only(self):
        # Tests [@ANCHOR: user_websites:website_enumerate_user_blogs]
        website = self.env["website"].search([], limit=1)
        locs = [page["loc"] for page in website._enumerate_pages()]
        self.assertIn(self.post.website_url, locs)
        self.assertIn("/burlowner/blog", locs)
        self.assertNotIn(self.draft.website_url, locs)
        self.assertFalse([loc for loc in locs if f"/blog/{self.blog_slug}" in loc])

    def test_10b_sitemap_lists_each_address_once(self):
        # Tests [@ANCHOR: user_websites:website_enumerate_user_blogs]
        website = self.env["website"].search([], limit=1)
        locs = [page["loc"] for page in website._enumerate_pages()]
        self.assertEqual(len(locs), len(set(locs)))

    def test_10c_a_capped_sitemap_keeps_the_most_recently_updated_posts(self):
        # Tests [@ANCHOR: user_websites:website_enumerate_user_blogs]
        stale = self.env["blog.post"].create(
            {
                "name": "Older Update",
                "blog_id": self.blog.id,
                "owner_user_id": self.owner.id,
                "is_published": True,
                "content": "<p>Older</p>",
            }
        )
        self.env.flush_all()
        # The stock order is newest id first: make the update order the opposite.
        self.env.cr.execute("UPDATE blog_post SET write_date = '2030-01-01' WHERE id = %s", [self.post.id])
        self.env.cr.execute("UPDATE blog_post SET write_date = '2001-01-01' WHERE id = %s", [stale.id])
        self.env.invalidate_all()
        website = self.env["website"].search([], limit=1)
        self.safe_patch_object(website_model, "SITEMAP_POSTS_MAX", new=1)
        locs = [page["loc"] for page in website._enumerate_pages()]
        self.assertIn(self.post.website_url, locs)
        self.assertNotIn(stale.website_url, locs)

    def test_11_a_new_blog_is_named_without_a_possessive(self):
        # Tests [@ANCHOR: user_websites:fn_main_new_blog_name]
        self.authenticate("burlother", "burlother")
        self.env.flush_all()
        self.url_open(
            "/burlother/create_blog",
            data={"csrf_token": odoo.http.Request.csrf_token(self)},
            method="POST",
            allow_redirects=False,
        )
        blog = self.env["blog.blog"].search([("owner_user_id", "=", self.other.id)])
        self.assertEqual(blog.name, "Burlother Blog")
        self.assertEqual(blog.site_path, "/burlother/blog")

    def _only_blogs(self, *keep):
        others = self.env["blog.blog"].search([("id", "not in", [b.id for b in keep])])
        others.write({"active": False})
        self.env.flush_all()

    def test_12_platform_blog_index_with_one_blog_redirects_to_it(self):
        # Tests [@ANCHOR: user_websites:COMM_owned_blog_path]
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_redirects]
        # A blog owned by a user with no site slug (perens.com's blog, 2026-10-29 outage).
        admin_blog = self.env["blog.blog"].create({"name": "Admin Blog", "owner_user_id": self.env.ref("base.user_admin").id})
        self._only_blogs(admin_blog)
        response = self.url_open("/blog", allow_redirects=False)
        self.assertEqual(response.status_code, 302)
        self.assertEqual(self._location(response), f"/blog/{self.env['ir.http']._slug(admin_blog)}")

    def test_13_platform_blog_index_with_two_blogs_lists_them(self):
        # Tests [@ANCHOR: user_websites:COMM_stock_blog_redirects]
        first = self.env["blog.blog"].create({"name": "Admin Blog", "owner_user_id": self.env.ref("base.user_admin").id})
        second = self.env["blog.blog"].create({"name": "Admin Blog Two", "owner_user_id": self.env.ref("base.user_admin").id})
        self._only_blogs(first, second)
        self.assertEqual(self.url_open("/blog", allow_redirects=False).status_code, 200)

    def test_99_blog_index_pages_reach_every_post(self):
        # Tests [@ANCHOR: user_websites:COMM_user_blog_index]
        """Page 2 of /<slug>/blog used to show page 1 again: the page number was ignored, so a member
        with more posts than one page held could not reach the rest."""
        self.env["blog.post"].create(
            {
                "name": "Second Notes",
                "blog_id": self.blog.id,
                "owner_user_id": self.owner.id,
                "is_published": True,
                "content": "<p>More</p>",
            }
        )
        self.env.flush_all()
        self.safe_patch_object(site_main, "BLOG_PAGE_SIZE", 1)
        titles = ("Dipole Notes", "Second Notes")
        first = self.url_open("/burlowner/blog")
        second = self.url_open("/burlowner/blog?page=2")
        self.assertEqual(second.status_code, 200)
        on_first = {title for title in titles if title in first.text}
        on_second = {title for title in titles if title in second.text}
        self.assertEqual(len(on_first), 1)
        self.assertEqual(on_first | on_second, set(titles))
        self.assertFalse(on_first & on_second)
