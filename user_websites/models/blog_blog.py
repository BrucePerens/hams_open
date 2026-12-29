# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).
from odoo import models, api, fields, _
from odoo.exceptions import AccessError, ValidationError

from .stored_content import clean_stored_content, member_owned, sanitize_exempt


# [@ANCHOR: user_websites_blog_blog_blog_blog]
class BlogBlog(models.Model):
    _name = "blog.blog"
    name = fields.Char(string="Name", default=lambda self: self._description)
    _inherit = ["blog.blog", "user_websites.owned.mixin"]

    site_path = fields.Char(
        string="Public Address",
        compute="_compute_site_path",
        help="/<callsign>/blog for a member's or group's blog; empty for any other blog.",
    )

    # [@ANCHOR: user_websites:blog_blog_site_path]
    # Verified by [@ANCHOR: test_user_blog_urls_use_the_callsign]
    def _compute_site_path(self):
        slugs = self._user_site_slugs()
        for blog in self:
            slug = slugs.get(blog.id)
            blog.site_path = f"/{slug}/blog" if slug else ""

    # One title per owner. The old UNIQUE(name, owner_user_id, user_websites_group_id) never fired:
    # one owner column is always NULL, and NULLs are distinct. Rows with no owner of that kind and rows the owner deleted (deleted_by_owner set) stay free.
    _name_user_uniq = models.UniqueIndex(
        "(name, owner_user_id) WHERE owner_user_id IS NOT NULL AND deleted_by_owner IS NULL", "You already have a blog with this exact title!"
    )
    _name_group_uniq = models.UniqueIndex(
        "(name, user_websites_group_id) WHERE user_websites_group_id IS NOT NULL AND deleted_by_owner IS NULL",
        "This group already has a blog with this exact title!",
    )

    def _lock_quota_rows(self, ids, group=False):
        # [@ANCHOR: user_websites:blog_quota_lock_rows]
        # Verified by [@ANCHOR: user_websites:test_blog_quota_race]
        """Write (no value change) the owner rows before the quota count. Two simultaneous creates would
        otherwise both count N-1: each REPEATABLE READ snapshot predates the other's commit. Writing a row the
        other request changed since the snapshot fails with a serialization failure, and Odoo runs the request
        again (same device as blog.post and website.page)."""
        if group:
            self.env.cr.execute("UPDATE user_websites_group SET id = id WHERE id = ANY(%s)", (sorted(ids),))  # audit-ignore-sql: write-lock on the owners' own rows
        else:
            self.env.cr.execute("UPDATE res_users SET id = id WHERE id = ANY(%s)", (sorted(ids),))  # audit-ignore-sql: write-lock on the owners' own rows

    def _check_blog_quota(self, vals_list):
        # [@ANCHOR: user_websites_blog_quota_check]

        # # Verified by [@ANCHOR: test_blog_quota_limit]
        # Adversarial security review, 2026-09-03: unlike website.page,
        # see [@ANCHOR: website_page_quota_check] -- blog.blog create() had no
        # quota at all -- any authenticated user could create unbounded
        # blog containers via direct RPC. Real default is small (5) since
        # a real user typically needs very few of these, unlike posts.
        # Deliberately no su/admin exemption here, matching
        # website.page's own established _get_page_limit() check exactly
        # -- that check is keyed purely on the owner_user_id field in the
        # payload, not on who the RPC caller is, and adding an exemption
        # here would be new, undiscussed behavior beyond what this
        # proposal's own fix is meant to close.
        owner_ids = [
            vals.get("owner_user_id") for vals in vals_list if vals.get("owner_user_id")
        ]
        # This check must not be keyed purely on owner_user_id (as
        # website.page's own check it was modeled on is): a batch that sets
        # user_websites_group_id
        # instead (every group-owned blog, reachable both from
        # controllers/main.py's create_blog route and, since
        # group_user_websites_user holds full 1,1,1,1 ir.model.access on
        # blog.blog, from direct RPC with an arbitrary distinct `name` per
        # call) would hit `if not owner_ids: return` and skip quota
        # entirely -- the exact "any authenticated user can create
        # unbounded blogs via direct RPC" hole this function exists to
        # close, reopened through the other of the mixin's two
        # mutually-exclusive ownership fields. See
        # docs/bug_hunt_claims/hams_open/user_websites/claims/
        # user_websites_blog_quota_check.md in hams_com for the full
        # writeup.
        group_ids = [
            vals.get("user_websites_group_id")
            for vals in vals_list
            if vals.get("user_websites_group_id")
        ]
        if not owner_ids and not group_ids:
            return
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )

        if owner_ids:
            unique_owner_ids = list(set(owner_ids))
            users = self.env["res.users"].with_user(svc_uid).browse(unique_owner_ids)
            limits = {user.id: user._get_blog_limit() for user in users}

            self._lock_quota_rows(unique_owner_ids)
            existing_counts = {u_id: 0 for u_id in unique_owner_ids}
            for owner, count in (
                self.env["blog.blog"]
                .with_user(svc_uid)
                ._read_group([("owner_user_id", "in", unique_owner_ids)], ["owner_user_id"], ["__count"])
            ):
                existing_counts[owner.id] = count

            batch_counts = {u_id: 0 for u_id in unique_owner_ids}
            for vals in vals_list:
                o_id = vals.get("owner_user_id")
                if o_id:
                    batch_counts[o_id] += 1

            for o_id in unique_owner_ids:
                if existing_counts[o_id] + batch_counts[o_id] > limits[o_id]:
                    raise ValidationError(
                        _("You have reached your limit of %s blogs.") % limits[o_id]
                    )

        if group_ids:
            unique_group_ids = list(set(group_ids))
            # No per-group configurable limit field exists yet (a real,
            # separate product decision -- should a group's limit scale
            # with its member count?); reuse the same global default a
            # lone user gets, applied to the group as a whole, as the
            # conservative floor that closes the unbounded-creation hole
            # without presuming an answer to that product question.
            group_limit = int(
                self.env["zero_sudo.security.utils"]._get_system_param(
                    "user_websites.global_blog_limit", 5
                )
            )
            self._lock_quota_rows(unique_group_ids, group=True)
            existing_group_counts = {g_id: 0 for g_id in unique_group_ids}
            for group, count in (
                self.env["blog.blog"]
                .with_user(svc_uid)
                ._read_group(
                    [("user_websites_group_id", "in", unique_group_ids)],
                    ["user_websites_group_id"],
                    ["__count"],
                )
            ):
                existing_group_counts[group.id] = count

            batch_group_counts = {g_id: 0 for g_id in unique_group_ids}
            for vals in vals_list:
                g_id = vals.get("user_websites_group_id")
                if g_id:
                    batch_group_counts[g_id] += 1

            for g_id in unique_group_ids:
                if existing_group_counts[g_id] + batch_group_counts[g_id] > group_limit:
                    raise ValidationError(
                        _("This group has reached its limit of %s blogs.") % group_limit
                    )

    # [@ANCHOR: user_websites:blog_blog_translation_refused]
    # Verified by [@ANCHOR: user_websites:test_member_content_translations]
    def _update_field_translations(self, field_name, translations, digest=None, source_lang=""):
        """write() drops a member's `content`, but Odoo's translation writer stores the value before it calls
        write(), so refuse it here."""
        if field_name == "content" and not sanitize_exempt(self.env):
            raise AccessError(_("Access Denied: You do not have permission to modify this blog's header."))
        return super()._update_field_translations(field_name, translations, digest=digest, source_lang=source_lang)

    @api.model
    def _clean_stored_translations(self, dry_run=False):
        # [@ANCHOR: user_websites:blog_blog_clean_stored_translations]
        # Verified by [@ANCHOR: user_websites:test_member_content_translations]
        """The same cleaning pass as blog.post's, for members' blog headers."""
        return clean_stored_content(member_owned(self), dry_run=dry_run)

    # [@ANCHOR: user_websites:COMM_blog_blog_create]
    @api.model_create_multi
    def create(self, vals_list):
        # See docs/bug_hunt_claims/.../acl_blog_post_and_blog_blog.md.
        # Unlike write()/unlink() below, create() must enforce the real
        # ir.model.access perm_create against the actual caller, not only
        # _check_proxy_ownership_create's own ownership-plausibility check:
        # creation proceeds via the service account (which always has
        # create=1), so without this a base.group_public caller could create
        # a blog owned by the shared public user account by explicitly passing
        # owner_user_id equal to their own (public) user id, bypassing
        # access_blog_blog_public's perm_create=0. self.check_access("create")
        # mirrors write()/unlink()'s own existing calls and is a no-op for
        # every legitimate caller (internal/portal/admin all hold
        # group_user_websites_user, which grants create=1, via implied_ids).
        self.check_access("create")
        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            self = self._fold_context_defaults(vals_list)
        self._check_proxy_ownership_create(vals_list)
        self._check_blog_quota(vals_list)
        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            # website_id is deliberately not in this whitelist: allowing it would let an
            # owner opt their own record out of multi-website tenant isolation (the same
            # gap closed in website_page.py's own create()/write()) -- stock
            # Odoo's website_domain() (`Domain('website_id', 'in', [False, *self.ids])`)
            # treats website_id=False as "visible on every website in the install," and
            # unlike blog.post's own website_id (related='blog_id.website_id',
            # readonly=True -- genuinely non-writable regardless of any allowlist),
            # blog.blog's website_id comes from stock website.multi.mixin and is a plain,
            # independently writable Many2one. The only legitimate setter
            # (controllers/main.py's create_blog) already runs via the
            # user_websites_service_account's own env, which the new 4th clause above
            # (matching website_page.py's own established exemption) now recognizes as
            # admin, so removing website_id here only ever affects a non-admin,
            # non-service-account caller, who had no legitimate reason to set it.
            allowed = {
                "name",
                "subtitle",
                "owner_user_id",
                "user_websites_group_id",
                "website_meta_title",
                "website_meta_description",
                "website_meta_keywords",
                "website_meta_og_img",
                "seo_name",
            }
            for vals in vals_list:
                for k in list(vals.keys()):
                    if k not in allowed:
                        del vals[k]

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )
        self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
        return super(BlogBlog, self_svc).create(vals_list)

    # [@ANCHOR: user_websites:COMM_blog_blog_check_access]
    def check_access(self, operation):
        """Proactively catch write/unlink access violations to prevent ir.rule INFO log spam."""
        if operation in ("write", "unlink") and not self.env.su and self:
            if self.env.user.has_group(
                "user_websites.group_user_websites_user"
            ) and not self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            ):
                user_id = self.env.user.id
                group_ids = self.mapped("user_websites_group_id").ids
                member_map = {}
                if group_ids:
                    svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                        "user_websites.user_websites_service_account"
                    )
                    groups = (
                        self.env["user.websites.group"]
                        .with_user(svc_uid)
                        .browse(group_ids)
                    )
                    for g in groups:
                        member_map[g.id] = set(g.member_ids.ids)

                for blog in self:
                    is_owner = blog.owner_user_id.id == user_id
                    is_group_member = (
                        blog.user_websites_group_id
                        and user_id
                        in member_map.get(blog.user_websites_group_id.id, set())
                    )
                    if not is_owner and not is_group_member:

                        raise AccessError(
                            _(
                                "Access Denied: You do not have permission to modify this blog."
                            )
                        )
        return super(BlogBlog, self).check_access(operation)

    # [@ANCHOR: user_websites:COMM_blog_blog_write]
    def write(self, vals):
        self.check_access("write")
        self._check_proxy_ownership_write(vals)
        if not (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_service_account"
            )
        ):
            # See create()'s own comment above -- same
            # multi-website-isolation-opt-out closure, applied here too. No legitimate write()
            # caller in this codebase sets website_id on an existing blog (grepped
            # controllers/main.py: both real writers of this field are create_vals
            # dicts passed to create(), never a write() call), so this is a pure
            # closure with no legitimate flow to preserve.
            allowed = {
                "name",
                "subtitle",
                "owner_user_id",
                "user_websites_group_id",
                "website_meta_title",
                "website_meta_description",
                "website_meta_keywords",
                "website_meta_og_img",
                "seo_name",
            }
            for k in list(vals.keys()):
                if k not in allowed:
                    del vals[k]

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )
        self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
        return super(BlogBlog, self_svc).write(vals)

    # [@ANCHOR: user_websites:COMM_blog_blog_unlink]
    def unlink(self):
        self.check_access("unlink")
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )
        self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
        return super(BlogBlog, self_svc).unlink()
