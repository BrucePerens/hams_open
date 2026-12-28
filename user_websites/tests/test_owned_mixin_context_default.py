# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved. This software is proprietary and confidential.
"""A `default_*` in a member's context must not fill what the member may not send."""
from odoo.exceptions import AccessError, UserError, ValidationError
from odoo.service.model import call_kw
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.tests.common import tagged


@tagged("post_install", "-at_install")
class TestOwnedMixinContextDefault(HamsTransactionCase):
    def test_a_context_default_cannot_make_a_blog_a_group_the_member_is_not_in_owns(self):
        member = self.env["res.users"].create(
            {"name": "cdg_uw", "login": "cdg_uw", "website_slug": "cdg-uw",
             "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])]}
        )
        group = self.env["user.websites.group"].create({"name": "CDG Group", "website_slug": "cdg-group"})
        model = self.env["blog.blog"].with_user(member)
        try:
            made = model.browse(call_kw(model, "create", [{"name": "CDG Blog"}], {"context": {"default_user_websites_group_id": group.id}}))
            self.env.flush_all()
        except (AccessError, UserError, ValidationError):
            return
        self.assertFalse(made.user_websites_group_id)

    def _member(self, login):
        return self.env["res.users"].create(
            {"name": login, "login": login, "website_slug": login.replace("_", "-"),
             "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])]}
        )

    def _create_as(self, member, model_name, vals, context):
        model = self.env[model_name].with_user(member)
        made = model.browse(call_kw(model, "create", [vals], {"context": context}))
        self.env.flush_all()
        return self.env[model_name].browse(made.id)

    # [@ANCHOR: user_websites:test_member_context_defaults]
    # Tests [@ANCHOR: user_websites:mixin_fold_context_defaults]
    def test_context_defaults_cannot_set_a_pages_view_key_website_or_markup(self):
        member = self._member("cdg_page")
        website = self.env["website"].search([], limit=1)
        page = self._create_as(
            member, "website.page", {"name": "CDG", "url": "/cdg-page/x", "type": "qweb"},
            {"default_key": "website.layout", "default_website_id": website.id,
             "default_arch": "<t t-name='cdg'><script>alert(1)</script></t>"},
        )
        self.assertNotEqual(page.key, "website.layout")
        self.assertFalse(page.website_id)
        self.assertNotIn("<script", page.arch_db or "")

    def test_a_context_default_cannot_skip_the_post_content_sanitizer(self):
        member = self._member("cdg_post")
        post = self._create_as(
            member, "blog.blog", {"name": "CDG own blog"}, {},
        )
        made = self._create_as(
            member, "blog.post", {"name": "CDG post", "blog_id": post.id},
            {"default_content": "<p>x</p><script>alert(1)</script>"},
        )
        self.assertNotIn("<script", made.content or "")

    def test_a_context_default_cannot_post_into_another_members_blog(self):
        owner, other = self._member("cdg_owner"), self._member("cdg_other")
        blog = self._create_as(owner, "blog.blog", {"name": "CDG theirs"}, {})
        try:
            made = self._create_as(other, "blog.post", {"name": "CDG intrusion"}, {"default_blog_id": blog.id})
        except (AccessError, UserError, ValidationError):
            return
        self.assertNotEqual(made.blog_id, blog)

    def test_a_context_default_cannot_file_an_appeal_already_decided(self):
        member = self._member("cdg_appeal")
        appeal = self._create_as(
            member, "content.violation.appeal", {"user_id": member.id, "reason": "please"}, {"default_state": "approved"}
        )
        self.assertEqual(appeal.state, "new")

    # [@ANCHOR: user_websites:test_suspended_member_cannot_publish_post]
    # Tests [@ANCHOR: user_websites:mixin_check_not_suspended_publish]
    def test_a_suspended_member_cannot_publish_a_post(self):
        member = self._member("cdg_susp")
        blog = self._create_as(member, "blog.blog", {"name": "CDG suspended"}, {})
        post = self._create_as(member, "blog.post", {"name": "CDG draft", "blog_id": blog.id}, {})
        member.is_suspended_from_websites = True
        as_member = post.with_user(member)
        with self.assertRaises(AccessError):
            call_kw(as_member.browse(), "write", [[post.id], {"is_published": True}], {})
        with self.assertRaises(AccessError):
            self._create_as(member, "blog.post", {"name": "CDG new", "blog_id": blog.id, "is_published": True}, {})
        self.assertFalse(post.is_published)
