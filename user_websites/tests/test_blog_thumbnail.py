# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""The author sets a blog post's thumbnail by hand: upload one, or pick a picture already in the post."""
import base64
import io
import uuid

from PIL import Image

from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


def _png(color="red"):
    out = io.BytesIO()
    Image.new("RGB", (400, 300), color).save(out, "PNG")
    return out.getvalue()


@tagged("post_install", "-at_install")
class TestBlogThumbnail(HamsHttpCase):
    def test_blog_post_thumbnail(self):
        # [@ANCHOR: test_blog_post_thumbnail]
        # Tests [@ANCHOR: user_websites:blog_post_thumbnail_from_form]
        # Tests [@ANCHOR: user_websites:UX_BLOG_THUMBNAIL]
        uid = uuid.uuid4().hex[:8]
        owner = self.env["res.users"].create(
            {"name": f"Thumb {uid}", "login": f"thumb_{uid}", "email": f"thumb_{uid}@example.com", "website_slug": f"thumb_{uid}", "password": f"pw-{uid}"}
        )
        blog = self.env["blog.blog"].create({"name": f"Thumb Blog {uid}", "website_id": self.env["website"].get_current_website().id, "owner_user_id": owner.id})
        picture = self.env["ir.attachment"].create(
            {"name": "body.png", "datas": base64.b64encode(_png("blue")), "mimetype": "image/png", "public": True, "res_model": "res.users", "res_id": owner.id}
        )
        src = f"/web/image/{picture.id}"
        post = self.env["blog.post"].create(
            {"name": f"Thumb Post {uid}", "blog_id": blog.id, "owner_user_id": owner.id, "is_published": True, "content": f'<p>x</p><p><img src="{src}"/></p>'}
        )
        self.authenticate(owner.login, f"pw-{uid}")
        form = self.url_open(f"/blog_post/edit/{post.id}").text
        self.assertIn(f'value="{src}"', form)
        token = form.split('name="csrf_token" value="')[1].split('"')[0]

        def save(files=None, **data):
            data.update({"csrf_token": token, "name": f"Thumb Post {uid}", "content": f'<p>x</p><p><img src="{src}"/></p>', "is_published": "on"})
            return self.url_open(f"/blog_post/edit/submit/{post.id}", data=data, files=files)

        self.assertEqual(save().status_code, 200)
        post.invalidate_recordset()
        self.assertFalse(post.thumbnail, "unset stays unset")
        save(thumb_choice=src)
        post.invalidate_recordset()
        self.assertTrue(post.thumbnail)
        first = post.thumbnail
        save(thumb_choice="/web/image/999999999")  # not in the post: ignored
        post.invalidate_recordset()
        self.assertEqual(post.thumbnail, first)
        # A private attachment named in the body is not copied into the public thumbnail.
        private = self.env["ir.attachment"].create(
            {"name": "private.png", "datas": base64.b64encode(_png("black")), "mimetype": "image/png", "public": False, "res_model": "res.users", "res_id": owner.id}
        )
        private_src = f"/web/image/{private.id}"
        post.content = f'<p>x</p><p><img src="{src}"/><img src="{private_src}"/></p>'
        self.env.flush_all()
        save(thumb_choice=private_src)
        post.invalidate_recordset()
        self.assertEqual(post.thumbnail, first, "a private attachment is never copied")
        post.content = f'<p>x</p><p><img src="{src}"/></p>'
        self.env.flush_all()
        save(files={"thumbnail": ("t.png", _png("green"), "image/png")})
        post.invalidate_recordset()
        self.assertNotEqual(post.thumbnail, first)
        bad = save(files={"thumbnail": ("t.png", b"not a picture", "image/png")})
        self.assertIn("could not be used", bad.text)
        post.invalidate_recordset()
        self.assertTrue(post.thumbnail)
        save(thumb_choice="none")
        post.invalidate_recordset()
        self.assertFalse(post.thumbnail)
        # The member's own blog index shows it.
        post.thumbnail = base64.b64encode(_png())
        self.env.flush_all()
        self.assertIn(f"/web/image/blog.post/{post.id}/thumbnail", self.url_open(f"/{owner.website_slug}/blog").text)
