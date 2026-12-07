# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""A page the owner deleted before a slug change is restored to its old address under the new slug."""
import uuid

import odoo.http
from odoo.tests import tagged
from odoo.addons.zero_sudo.tests.common import HamsHttpCase


@tagged("post_install", "-at_install")
class TestRehomeDeletedPageAddress(HamsHttpCase):
    # Tests [@ANCHOR: user_websites:fn_rehome_site]
    def test_a_deleted_page_restores_to_its_address_under_the_new_slug(self):
        unique = uuid.uuid4().hex[:8]
        user = self.env["res.users"].create({
            "name": f"Rename {unique}", "login": f"rename_{unique}", "password": "rename", "email": f"rename_{unique}@example.com",
            "website_slug": f"rename-{unique}",
            "group_ids": [(6, 0, [self.env.ref("base.group_portal").id, self.env.ref("user_websites.group_user_websites_user").id])],
        })
        page = self.env["website.page"].create({
            "url": f"/rename-{unique}/about", "name": "About", "type": "qweb", "website_id": self.env["website"].search([], limit=1).id,
            "arch_base": '<t t-name="x"><t t-call="website.layout"><div id="wrap">x</div></t></t>',
            "owner_user_id": user.id, "website_published": True,
        })
        self.authenticate(user.login, "rename")
        token = odoo.http.Request.csrf_token(self)
        self.url_open(f"/my/site/rename-{unique}/page/{page.id}/delete", data={"csrf_token": token}, method="POST", allow_redirects=False)
        user.website_slug = f"renamed-{unique}"
        self.env.invalidate_all()
        response = self.url_open(f"/my/site/renamed-{unique}/page/{page.id}/restore", data={"csrf_token": token}, method="POST", allow_redirects=False)
        self.assertEqual(response.status_code, 303, response.text[:200])
        self.assertEqual(self.env["website.page"].browse(page.id).url, f"/renamed-{unique}/about")
