# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).
from odoo import models, fields, api, _
from odoo.exceptions import AccessError, ValidationError
from odoo.tools import html_sanitize

from .member_html import sanitize_headline
from .stored_content import clean_stored_content, member_owned, sanitize_exempt
import time
import hashlib
import hmac
import logging
from markupsafe import Markup

_logger = logging.getLogger(__name__)


# [@ANCHOR: user_websites_blog_post_blog_post]
class BlogPost(models.Model):
    _name = "blog.post"
    name = fields.Char(string="Name", default=lambda self: self._description)
    _inherit = ["blog.post", "user_websites.owned.mixin"]

    thumbnail = fields.Image(
        string="Thumbnail", max_width=320, max_height=320, copy=False,
        help="The small picture the author chose for the post's place in lists. Unset: lists show none (news posts fall back to their automatic link thumbnail).",
    )

    name_html = fields.Html(
        string="Headline with bold and italic", sanitize=False, copy=False,
        help="The title with bold and italic, written only through _headline_vals. Unset when the title is plain.",
    )

    view_count = fields.Integer(
        string="View Count", default=0, help="Privacy-friendly tracking of post views."
    )

    # One title per owner. The old UNIQUE(name, owner_user_id, user_websites_group_id) never fired:
    # one owner column is always NULL, and NULLs are distinct. Rows with no owner of that kind and rows the owner deleted (deleted_by_owner set) stay free.
    _name_user_uniq = models.UniqueIndex(
        "(name, owner_user_id) WHERE owner_user_id IS NOT NULL AND deleted_by_owner IS NULL", "You already have a blog post with this exact title!"
    )
    _name_group_uniq = models.UniqueIndex(
        "(name, user_websites_group_id) WHERE user_websites_group_id IS NOT NULL AND deleted_by_owner IS NULL",
        "This group already has a blog post with this exact title!",
    )

    # [@ANCHOR: user_websites:blog_post_headline_vals]
    # Verified by [@ANCHOR: test_blog_post_headline_vals]
    @api.model
    def _headline_vals(self, vals):
        """Makes `vals` consistent about the headline: name_html is cleaned to bold and italic only and sets the plain
        `name`; a new plain `name` alone (a rename) drops a stale rich form."""
        if "name_html" in vals:
            rich, plain = sanitize_headline(vals["name_html"])
            vals["name_html"] = rich
            if rich:
                vals["name"] = plain
        elif "name" in vals:
            vals["name_html"] = False

    # [@ANCHOR: user_websites:blog_post_website_url]
    # Verified by [@ANCHOR: test_user_blog_urls_use_the_callsign]
    def _compute_website_url(self):
        """A member's or group's post lives at /<callsign>/blog/<post-slug>, not at /blog/<blog>/<post>.

        Every consumer of website_url (the "View" links, the weekly digest, the Atom feed, the
        sitemap, search results, the website builder's own buttons) therefore gets the one public
        address. The post slug keeps Odoo's "-<id>" tail, so it names exactly one post even when
        two titles slugify alike.
        """
        super()._compute_website_url()
        slugs = self._user_site_slugs()
        for post in self:
            site_slug = slugs.get(post.id)
            if site_slug:
                post_slug = self.env["ir.http"]._slug(post)
                post.website_url = f"/{site_slug}/blog/{post_slug}"

    # [@ANCHOR: user_websites:COMM_blog_post_invalidate_cloudflare_cache]
    def _invalidate_cloudflare_cache(self):
        """Purge the global Cache-Tag at the edge."""
        # `self.env["cloudflare.purge.queue"]` is
        # a plain model accessor -- an always-empty recordset, truthy only
        # after an actual search/browse returns rows, and it raises
        # KeyError immediately (before reaching this line at all) if the
        # model were unregistered. `cloudflare` is also a hard dependency
        # of this module's own __manifest__.py, so that KeyError case
        # can't happen here anyway. A guard like `if not purge_queue: return`
        # would therefore always be true and always return -- this whole
        # method, including the enqueue_tags() call below, would be dead code
        # that never actually purges anything. (test_audit_edge_cases.py's
        # setUp() already mocks CloudflarePurgeQueue.enqueue_tags/
        # enqueue_urls "to prevent Cloudflare cache purge hooks from
        # leaking queue records during tests" -- confirming the intent
        # is for this call to actually fire.) See
        # docs/bug_hunt_claims/hams_open/user_websites/claims/
        # invalidate_cloudflare_cache.md in hams_com for the full writeup.

        # ADR 0078: Pre-fetch related fields to prevent N+1 queries in the loop
        self.mapped("owner_user_id.website_slug")
        self.mapped("user_websites_group_id.website_slug")

        # Group tags per website so a purge from a context with no
        # `request.website` (back-office JSON-RPC, cron) still targets the
        # post's own website's zone rather than guessing.
        tags_by_website = {}
        for rec in self:
            slug = (
                rec.owner_user_id.website_slug
                or rec.user_websites_group_id.website_slug
            )
            if slug:
                wid = rec.website_id.id or None
                tags_by_website.setdefault(wid, set()).add(f"site-{slug}")
        if not tags_by_website:
            return
        # A failure to enqueue an edge purge must never fail the user's own
        # create/write/unlink (helpdesk ticket 70). The savepoint keeps a DB
        # error here from poisoning the caller's transaction.
        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "cloudflare.user_cloudflare_purge"
            )
            queue = self.env["cloudflare.purge.queue"].with_user(svc_uid)
            with self.env.cr.savepoint():
                for wid, tags in tags_by_website.items():
                    queue.enqueue_tags(sorted(tags), website_id=wid)
        except AccessError:
            _logger.debug("Cloudflare purge access denied")
        except Exception:  # audit-ignore-catch-all: # Tested by [@ANCHOR: user_websites:test_cloudflare_purge_failsafe]
            _logger.warning(
                "Cloudflare purge enqueue failed for blog.post %s; the edge "
                "copy stays until its TTL expires.",
                self.ids,
                exc_info=True,
            )

    # [@ANCHOR: user_websites:COMM_get_blog_urls]
    def _get_blog_urls(self):
        """Helper method to construct the blog index URLs for Cloudflare cache invalidation."""
        urls = set()
        # ADR 0078: Pre-fetch related fields
        self.mapped("owner_user_id.website_slug")
        self.mapped("user_websites_group_id.website_slug")

        for post in self:
            if post.owner_user_id and post.owner_user_id.website_slug:
                urls.add(f"/{post.owner_user_id.website_slug}/blog")
            elif (
                post.user_websites_group_id and post.user_websites_group_id.website_slug
            ):
                urls.add(f"/{post.user_websites_group_id.website_slug}/blog")
        return list(urls)

    def _lock_quota_rows(self, ids, group=False):
        # [@ANCHOR: user_websites:post_quota_lock_rows]
        # Verified by [@ANCHOR: user_websites:test_post_quota_race]
        """Write (no value change) the owner rows before the quota count. Two simultaneous creates would
        otherwise both count N-1: each REPEATABLE READ snapshot predates the other's commit. Writing a row the
        other request changed since the snapshot fails with a serialization failure, and Odoo runs the request
        again (the same device as the image cap in owner_site)."""
        if group:
            self.env.cr.execute("UPDATE user_websites_group SET id = id WHERE id = ANY(%s)", (sorted(ids),))  # audit-ignore-sql: write-lock on the owners' own rows
        else:
            self.env.cr.execute("UPDATE res_users SET id = id WHERE id = ANY(%s)", (sorted(ids),))  # audit-ignore-sql: write-lock on the owners' own rows

    def _check_blog_post_quota(self, vals_list):
        # [@ANCHOR: user_websites_blog_post_quota_check]

        # # Verified by [@ANCHOR: test_blog_post_quota_limit]
        # Adversarial security review, 2026-09-03: unlike website.page,
        # see [@ANCHOR: website_page_quota_check] -- blog.post create() had no
        # quota at all -- any authenticated user could create unbounded
        # posts via direct RPC, each one also enqueuing a real Cloudflare
        # cache purge and a distributed cache-invalidation notify.
        # Deliberately no su/admin exemption here, matching
        # website.page's own established _get_page_limit() check exactly
        # -- keyed purely on the owner_user_id field in the payload, not
        # on who the RPC caller is.
        owner_ids = [
            vals.get("owner_user_id") for vals in vals_list if vals.get("owner_user_id")
        ]
        # This check must not be keyed purely on owner_user_id (as
        # website.page's own check it was modeled on is): a batch that sets
        # user_websites_group_id
        # instead (every group-owned post, reachable from a group member
        # via direct RPC since group_user_websites_user holds full
        # 1,1,1,1 ir.model.access on blog.post) would hit `if not owner_ids:
        # return` and skip quota entirely -- the exact "any
        # authenticated user can create unbounded posts via direct RPC,
        # each one enqueuing a real Cloudflare purge" hole this function
        # exists to close, reopened through the other of the
        # mixin's two mutually-exclusive ownership fields. See
        # docs/bug_hunt_claims/hams_open/user_websites/claims/
        # user_websites_blog_post_quota_check.md in hams_com for the full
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
            limits = {user.id: user._get_blog_post_limit() for user in users}

            self._lock_quota_rows(unique_owner_ids)
            existing_counts = {u_id: 0 for u_id in unique_owner_ids}
            for owner, count in (
                self.env["blog.post"]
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
                        _("You have reached your limit of %s blog posts.") % limits[o_id]
                    )

        if group_ids:
            unique_group_ids = list(set(group_ids))
            # No per-group configurable limit field exists yet (a real,
            # separate product decision -- should a group's post limit
            # scale with member count?); reuse the same global default a
            # lone user gets, applied to the group as a whole, as the
            # conservative floor that closes the unbounded-creation hole
            # without presuming an answer to that product question.
            group_limit = int(
                self.env["zero_sudo.security.utils"]._get_system_param(
                    "user_websites.global_blog_post_limit", 500
                )
            )
            self._lock_quota_rows(unique_group_ids, group=True)
            existing_group_counts = {g_id: 0 for g_id in unique_group_ids}
            for group, count in (
                self.env["blog.post"]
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
                        _("This group has reached its limit of %s blog posts.") % group_limit
                    )

    # [@ANCHOR: user_websites:blog_post_content_sanitize]
    # Verified by [@ANCHOR: test_blog_post_orm_content_sanitized]
    @api.model
    def _sanitize_member_content(self, vals):
        """Sanitize a member's `content` on the ORM path.

        blog.post.content is declared sanitize=False (the blog editor writes raw snippet
        markup), so the ORM does nothing for it. The edit route sanitizes, but `create`/`write`
        accept `content` from any member over JSON-RPC too, which skipped that and stored
        script, handlers and hostile SVG for every reader. html_sanitize() is the same call
        the route makes, and keeps a schematic as allowlisted SVG (zero_sudo.svg_sanitizer).
        """
        if vals.get("content"):
            vals["content"] = html_sanitize(vals["content"])

    # [@ANCHOR: user_websites:blog_post_translation_sanitize]
    # Verified by [@ANCHOR: user_websites:test_member_content_translations]
    def _update_field_translations(self, field_name, translations, digest=None, source_lang=""):
        """Sanitize a member's `content` in every language.

        Odoo's translation writer (behind update_field_translations and /website/field/translation/update)
        stores all the languages it is given and then calls write() with the current language's value only,
        so _sanitize_member_content() never sees the others. Each stored language is cleaned after it.
        """
        res = super()._update_field_translations(field_name, translations, digest=digest, source_lang=source_lang)
        if field_name == "content" and not sanitize_exempt(self.env):
            clean_stored_content(self)
        return res

    @api.model
    def _clean_stored_translations(self, dry_run=False):
        # [@ANCHOR: user_websites:clean_stored_translations]
        # Verified by [@ANCHOR: user_websites:test_member_content_translations]
        """One cleaning pass over members' posts (run by the 0.15 migration; safe to repeat). Posts with no
        member owner, or an administrator's, are staff-written and keep their raw markup. With dry_run nothing
        is written."""
        found = clean_stored_content(member_owned(self), dry_run=dry_run)
        if found and not dry_run:
            posts = self.browse(sorted({f["id"] for f in found}))
            utils = self.env["zero_sudo.security.utils"]
            for url in posts._get_blog_urls():
                utils._notify_cache_invalidation("blog.post", url)
            posts._invalidate_cloudflare_cache()
        return found

    # [@ANCHOR: user_websites:COMM_blog_post_create]
    @api.model_create_multi
    def create(self, vals_list):
        # # Tested by [@ANCHOR: user_websites:test_group_blog_post_creation]

        # # Tested by [@ANCHOR: user_websites:test_tour_create_blog]

        # See docs/bug_hunt_claims/.../acl_blog_post_and_blog_blog.md.
        # Unlike write()/unlink() below, create() must enforce the real
        # ir.model.access perm_create against the actual caller, not only
        # _check_proxy_ownership_create's own ownership-plausibility check:
        # creation proceeds via the service account (which always has
        # create=1), so without this a base.group_public caller could create
        # a post owned by the shared public user account by explicitly passing
        # owner_user_id equal to their own (public) user id, bypassing
        # access_blog_post_public's perm_create=0. self.check_access("create")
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
        for vals in vals_list:
            self._headline_vals(vals)
        self._check_proxy_ownership_create(vals_list)
        self._check_blog_post_quota(vals_list)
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
            allowed = {
                "name",
                "thumbnail",
                "name_html",
                "content",
                "is_published",
                "owner_user_id",
                "user_websites_group_id",
                "blog_id",
                "website_id",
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
                self._sanitize_member_content(vals)
                if vals.get("blog_id"):
                    self.env["blog.blog"].browse(vals["blog_id"]).check_access("write")
            self._check_not_suspended_publish(vals_list)
        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "user_websites.user_websites_service_account"
            )
            # ADR-0001: All service account mutations must include appropriate context
            self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
            posts = super(BlogPost, self_svc).create(vals_list)
        except AccessError:
            posts = super(BlogPost, self).create(vals_list)

        utils = self.env["zero_sudo.security.utils"]
        for url in posts._get_blog_urls():
            utils._notify_cache_invalidation("blog.post", url)

        posts._invalidate_cloudflare_cache()
        return posts

    # [@ANCHOR: user_websites:COMM_blog_post_check_access]
    def check_access(self, operation):
        """
        Proactively catch write/unlink access violations to prevent ir.rule INFO log spam
        when the frontend evaluates edit capabilities.
        """
        if operation in ("write", "unlink") and not self.env.su and self:
            if self.env.user.has_group(
                "user_websites.group_user_websites_user"
            ) and not self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            ):
                user_id = self.env.user.id

                # ADR-0022: Pre-fetch group memberships to prevent N+1 lazy-load queries in the loop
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

                for post in self:
                    is_owner = post.owner_user_id.id == user_id
                    is_group_member = (
                        post.user_websites_group_id
                        and user_id
                        in member_map.get(post.user_websites_group_id.id, set())
                    )
                    if not is_owner and not is_group_member:

                        raise AccessError(
                            _(
                                "Access Denied: You do not have permission to modify this post."
                            )
                        )
        return super(BlogPost, self).check_access(operation)

    # [@ANCHOR: user_websites:COMM_blog_post_write]
    def write(self, vals):
        self.check_access("write")
        self._headline_vals(vals)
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
            allowed = {
                "name",
                "thumbnail",
                "name_html",
                "content",
                "is_published",
                "owner_user_id",
                "user_websites_group_id",
                "blog_id",
                "website_id",
                "website_meta_title",
                "website_meta_description",
                "website_meta_keywords",
                "website_meta_og_img",
                "seo_name",
            }
            for k in list(vals.keys()):
                if k not in allowed:
                    del vals[k]
            self._sanitize_member_content(vals)
            if vals.get("blog_id"):
                self.env["blog.blog"].browse(vals["blog_id"]).check_access("write")
            self._check_not_suspended_publish([vals], self)

        urls_to_invalidate = self._get_blog_urls()

        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "user_websites.user_websites_service_account"
            )
            # ADR-0001: All service account mutations must include appropriate context
            self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
            res = super(BlogPost, self_svc).write(vals)
        except AccessError:
            res = super(BlogPost, self).write(vals)

        # "owner_user_id"/"user_websites_group_id" are included: an
        # (admin/service-account-only, per
        # _check_proxy_ownership_write) ownership transfer moves this post
        # from one owner/group's blog index to another's without touching
        # is_published/name/content at all, so without them a pure
        # ownership-transfer write would invalidate neither the old nor the new blog index's distributed
        # cache entry. urls_to_invalidate
        # (captured before the write, above) already holds the pre-transfer
        # URL; _get_blog_urls() below now naturally picks up the
        # post-transfer one via self's refreshed owner_user_id/
        # user_websites_group_id.
        if (
            "is_published" in vals
            or "name" in vals
            or "content" in vals
            or "owner_user_id" in vals
            or "user_websites_group_id" in vals
        ):
            new_urls = self._get_blog_urls()
            all_urls = list(set(urls_to_invalidate + new_urls))
            utils = self.env["zero_sudo.security.utils"]
            if all_urls:
                utils._notify_cache_invalidation("blog.post", all_urls)

        self._invalidate_cloudflare_cache()
        return res

    # [@ANCHOR: user_websites:COMM_blog_post_unlink]
    def unlink(self):
        self.check_access("unlink")

        urls_to_invalidate = self._get_blog_urls()
        self._invalidate_cloudflare_cache()

        try:
            svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                "user_websites.user_websites_service_account"
            )
            # ADR-0001: All service account mutations must include appropriate context
            self_svc = self.with_user(svc_uid).with_context(mail_notrack=True)
            res = super(BlogPost, self_svc).unlink()
        except AccessError:
            res = super(BlogPost, self).unlink()

        utils = self.env["zero_sudo.security.utils"]
        if urls_to_invalidate:
            utils._notify_cache_invalidation("blog.post", urls_to_invalidate)

        return res

    @api.private
    @api.model
    def send_weekly_digest(self):
        # [@ANCHOR: send_weekly_digest]

        # # Verified by [@ANCHOR: test_weekly_digest_secret]

        # # Verified by [@ANCHOR: bypass_weekly_digest_mail_template]

        # # Tested by [@ANCHOR: user_websites:test_subscribe_to_site]

        # # Tested by [@ANCHOR: user_websites:test_subscription_creation]
        """
        Cron job method to send a weekly email digest.
        """
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "user_websites.user_websites_service_account"
        )

        last_processed_id = int(
            self.env["zero_sudo.security.utils"]._get_system_param(
                "user_websites.last_digest_id", "0"
            )
            or "0"
        )

        digests = (
            self.env["user_websites.weekly_digest_view"]
            .with_user(svc_uid)
            .search([("id", ">", last_processed_id)], order="id asc", limit=50)
        )

        if not digests:
            # See docs/bug_hunt_claims/.../acl_svc_infra_models.md.
            # Writing via the raw ir.config_parameter model under
            # the service account would require access_ir_config_parameter_svc
            # -- a broad, unscoped ACL grant to EVERY system parameter in the
            # instance, entirely bypassing the whitelist mechanism
            # (_get_param_write_whitelist) this codebase built specifically to
            # bound config-parameter access. "user_websites.last_digest_id" is
            # already in that whitelist, so _set_system_param() is a drop-in
            # replacement with no behavior change, and lets the raw ACL grant
            # be removed.
            self.env["zero_sudo.security.utils"]._set_system_param(
                "user_websites.last_digest_id", "0"
            )
            return

        template = self.env.ref(
            "user_websites.email_template_weekly_digest", raise_if_not_found=False
        )
        if not template:
            return

        base_url = self.env["zero_sudo.security.utils"]._get_system_param(
            "web.base.url"
        )
        db_secret = self.env["zero_sudo.security.utils"]._get_crypto_secret()
        if not db_secret:
            _logger.error(
                "Security Alert: Crypto secret is not configured. Weekly digest tokens cannot be generated."
            )
            return

        for digest in digests:
            partner = digest.partner_id
            if not partner or not partner.email:
                continue

            timestamp = int(time.time())
            message = f"{digest.owner_model}-{digest.owner_record_id}-{partner.id}-{timestamp}".encode(
                "utf-8"
            )
            token = hmac.new(
                db_secret.encode("utf-8"), message, hashlib.sha256
            ).hexdigest()
            unsub_url = f"{base_url}/website/unsubscribe/{digest.owner_model}/{digest.owner_record_id}/{partner.id}/{timestamp}/{token}"

            headers = {
                # The URI must be wrapped in a SINGLE pair of angle brackets
                # (`<https://.../unsub>`) per RFC 2369/8058, not doubled
                # ("<<{unsub_url}>>"); a
                # lenient `<([^>]+)>`-style header parser matches the
                # first "<" through the first ">" and so extracts
                # "<https://.../unsub" (a leading stray "<" still
                # attached, an invalid URL) instead of the real one,
                # breaking RFC 8058 one-click unsubscribe compliance for
                # any mail client/provider that parses strictly. Note that
                # test_01_weekly_digest_and_unsubscribe_headers recovers the URL
                # with `.strip("<>")`, which strips an arbitrary run of
                # matching characters from both ends and so tolerates extra
                # brackets either way; it does not check bracket count.
                "List-Unsubscribe": f"<{unsub_url}>",
                "List-Unsubscribe-Post": "List-Unsubscribe=One-Click",
            }

            try:
                with self.env.cr.savepoint():
                    post_ids = [int(pid) for pid in digest.post_ids_string.split(",") if pid]
                    posts = self.env["blog.post"].with_user(svc_uid).browse(post_ids)
                    post_links_html = "".join(
                        Markup("<li><a href='{}'>{}</a></li>").format(f"{base_url}{p.website_url}", p.name)
                        for p in posts
                    )

                    ctx = {
                        "author_name": digest.author_name,
                        "post_links": Markup(post_links_html),
                        "email_to": partner.email,
                        "unsub_url": unsub_url,
                    }
                    email_vals = {
                        "headers": repr(headers),
                        "recipient_ids": [(4, partner.id)],
                        # The template's own email_to is blanked: To plus recipient_ids sends the digest twice.
                        "email_to": False,
                    }
                    mail_svc = self.env["zero_sudo.security.utils"]._get_service_uid(
                        "zero_sudo.mail_service_internal"
                    )
                    template.with_user(mail_svc).with_context(**ctx).send_mail(digest.first_post_id, force_send=False, email_values=email_vals)   # audit-ignore-mail: Tested by [@ANCHOR: COMM_test_weekly_digest_mail_template]  # fmt: skip
            except Exception as exc:  # audit-ignore-catch-all: one failing subscriber must not block the rest; Tested by [@ANCHOR: user_websites:test_weekly_digest_one_bad_subscriber]
                # Only the row id and exception type are logged: messages and the row can name a subscriber (PII).
                _logger.warning("Weekly digest failed for digest row %s (%s); continuing", digest.id, type(exc).__name__)

        if len(digests) == 50:
            self.env["zero_sudo.security.utils"]._set_system_param(
                "user_websites.last_digest_id", str(digests[-1].id)
            )
            self.env.ref("user_websites.ir_cron_send_weekly_digest")._trigger()
        else:
            self.env["zero_sudo.security.utils"]._set_system_param(
                "user_websites.last_digest_id", "0"
            )
