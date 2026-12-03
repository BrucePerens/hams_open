# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).
"""
This file extends the built-in Odoo `res.users` model to add fields and logic
specific to the user websites functionality.
"""

import time
import os
import odoo
import logging
from concurrent.futures import ThreadPoolExecutor

from odoo.addons.distributed_redis_cache.redis_cache import (
    distributed_cache,
    notify_model_invalidation,
)
from odoo import models, fields, api, _
from odoo.exceptions import ValidationError, AccessError
from psycopg2 import IntegrityError
from odoo.addons.edge_routing.utils import reserved_slug_words
from odoo.addons.user_websites.models.member_html import menu_pages
from odoo.addons.user_websites.models import site_slug
from odoo.addons.edge_routing.utils import slugify
import psycopg2
from odoo.modules.registry import Registry


BACKGROUND_EXECUTOR = ThreadPoolExecutor(max_workers=4)
_logger = logging.getLogger(__name__)

UNPUBLISH_INCIDENT_SOURCE = "User Websites: background unpublish"


# A permanently failing erasure is retried by the cron this many times, then left for an operator (and paged).
GDPR_ERASURE_MAX_ATTEMPTS = 6


def _pager_incident_model(env):
    # [@ANCHOR: user_websites:COMM_unpublish_pager_incident_model]
    """The pager.incident model as the pager service user, or None when pager_duty is not installed.

    A tenant instance can run this module without pager_duty; there the log line is the only signal.
    """
    if "pager.incident" not in env:
        return None
    return env["zero_sudo.security.utils"]._get_service_env(
        "pager_duty.user_pager_service_internal"
    )["pager.incident"]


def _report_unpublish_failure(env, description, source=None):
    # [@ANCHOR: user_websites:COMM_report_unpublish_failure]
    """Open a pager incident saying a suspension's background unpublish did not finish.

    The member's content stays published while this is open, so a log line alone is not enough.
    Reporting must never raise out of the background thread (nobody awaits it).
    """
    try:
        incidents = _pager_incident_model(env)
        if incidents is None:
            return False
        # Odoo 19's Many2many.write_real() re-checks res.partner read as the transaction's default env,
        # so the pager service account must be that env while it posts on the incident (see cloudflare's
        # purge queue, which does the same).
        transaction = incidents.env.transaction
        previous = transaction.default_env
        transaction.default_env = incidents.env
        try:
            incidents.report_incident(
                {"source": source or UNPUBLISH_INCIDENT_SOURCE, "severity": "high", "description": description}
            )
            env.cr.commit()
        finally:
            transaction.default_env = previous
        return True
    except Exception:  # audit-ignore-catch-all: reporting a failure must not raise out of an un-awaited background thread; the original failure is already logged
        _logger.exception("Could not open the pager incident for a failed background unpublish")
        return False


# [@ANCHOR: user_websites:COMM_async_unpublish_content]
def _async_unpublish_content(db_name, user_ids):
    """Unpublishes user content in the background to prevent transaction lock exhaustion."""
    registry = Registry(db_name)
    cr = registry.cursor()
    try:
        # ADR-0001: Execute operations under a dedicated service account instead of SUPERUSER_ID
        cr.execute("SELECT id FROM res_users WHERE login = 'sys_provisioner'")
        row = cr.fetchone()
        if not row:
            _logger.error("Background unpublish for users %s not run: sys_provisioner is missing", user_ids)
            return
        svc_id = row[0]
        env = odoo.api.Environment(cr, svc_id, {})
        try:
            env_svc = env["zero_sudo.security.utils"]._get_service_env(
                "user_websites.user_websites_service_account"
            )

            while True:
                pages = env_svc["website.page"].search(
                    [
                        ("owner_user_id", "in", user_ids),
                        ("website_published", "=", True),
                    ],
                    limit=5000,
                )
                if not pages:
                    break
                pages.write({"website_published": False})
                env.cr.commit()
                if len(pages) < 5000:
                    break
                if not os.environ.get("ODOO_DISABLE_SLEEPS"):
                    time.sleep(0.1)  # audit-ignore-sleep

            while True:
                posts = env_svc["blog.post"].search(
                    [
                        ("owner_user_id", "in", user_ids),
                        ("is_published", "=", True),
                    ],
                    limit=5000,
                )
                if not posts:
                    break
                posts.write({"is_published": False})
                env.cr.commit()
                if len(posts) < 5000:
                    break
                if not os.environ.get("ODOO_DISABLE_SLEEPS"):
                    time.sleep(0.1)  # audit-ignore-sleep

            while True:
                blogs = env_svc["blog.blog"].search(
                    [("owner_user_id", "in", user_ids)], limit=5000
                )
                if not blogs:
                    break
                blogs.write({"active": False})
                env.cr.commit()
                if len(blogs) < 5000:
                    break
                if not os.environ.get("ODOO_DISABLE_SLEEPS"):
                    time.sleep(0.1)  # audit-ignore-sleep
        except (odoo.exceptions.AccessError, odoo.exceptions.ValidationError) as e:
            env.cr.rollback()
            _logger.error("Background unpublish business logic failure: %s", e)
            _report_unpublish_failure(
                env, f"Unpublishing the content of users {user_ids} failed ({type(e).__name__}); it is still published."
            )
        except (KeyError, ValueError, psycopg2.Error) as e:  # audit-ignore-catch-all
            # psycopg2.Error: a deadlock or lock timeout against the member's own edits; nothing awaits this thread's
            # Future, so without the page the content would stay published with no signal (the group version catches it).
            env.cr.rollback()
            _logger.error("Fatal error during background unpublish: %s", e)
            _report_unpublish_failure(
                env, f"Unpublishing the content of users {user_ids} failed ({type(e).__name__}); it is still published."
            )
    finally:
        cr.close()


# [@ANCHOR: user_websites_res_users_res_users]
class ResUsers(models.Model):
    """
    Inherits from `res.users` to add features for personal user websites.
    """

    _name = "res.users"
    _inherit = ["res.users", "edge.routing.mixin"]
    _website_slug_format = models.Constraint("CHECK(website_slug IS NULL OR website_slug = '' OR website_slug ~ '^[a-z0-9\\-]+$')", 'The Website Slug can only contain lowercase letters, numbers, and hyphens.')

    # [@ANCHOR: user_websites:COMM_register_hook]
    def _register_hook(self):
        super(ResUsers, self)._register_hook()
        # Early initialization of sys_provisioner to satisfy cross-module dependencies
        # Runs before any XML data files are processed, bypassing Uninstalled Module parse errors
        with self.env.cr.savepoint():
            existing = (
                self.env["res.users"]
                .with_context(active_test=False)
                .search([("login", "=", "sys_provisioner")], limit=1)
            )
            if not existing:
                company_id = self.env.ref("base.main_company").id
                user = self.env["res.users"].create(
                    {
                        "name": "System Provisioner",
                        "login": "sys_provisioner",
                        "company_id": company_id,
                        "company_ids": [(4, company_id)],
                        "notification_type": "email",
                        "is_service_account": True,
                        "active": True,
                    }
                )
            else:
                user = existing

            xml_exists = self.env["ir.model.data"].search(
                [
                    ("module", "=", "user_websites"),
                    ("name", "=", "user_websites_service_account"),
                ],
                limit=1,
            )
            if not xml_exists:
                self.env["ir.model.data"].create(
                    {
                        "module": "user_websites",
                        "name": "user_websites_service_account",
                        "model": "res.users",
                        "res_id": user.id,
                        "noupdate": True,
                    }
                )

    @property
    # [@ANCHOR: user_websites:fn_users_self_writeable_fields]
    def SELF_WRITEABLE_FIELDS(self):
        """ADR-0015: Self-Writeable Fields Idiom"""
        # Verified by [@ANCHOR: test_user_websites_self_writeable_fields]
        return super().SELF_WRITEABLE_FIELDS + [
            "privacy_show_in_directory",
            "website_slug",
        ]

    # --- Field Definitions ---
    website_slug = fields.Char(
        string="Website Slug",
        index="trigram",
        help="The URL-friendly identifier for the user's site. Alphanumeric and hyphens only.",
    )

    def _user_websites_menu_pages(self):
        # [@ANCHOR: user_websites:fn_users_user_websites_menu_pages]
        """The site's own published pages for its navbar (see member_html.menu_pages)."""
        self.ensure_one()
        return menu_pages(self.env, "owner_user_id", self.id, self.website_slug) if self.website_slug else []

    @api.constrains("website_slug")
    # [@ANCHOR: user_websites:COMM_res_users_check_reserved_slugs]
    def _check_reserved_slugs(self):
        for record in self:
            if record.website_slug and record.website_slug.lower() in reserved_slug_words(self.env):
                raise ValidationError(
                    _("The slug '%s' is reserved and cannot be used.") % record.website_slug
                )

    website_page_limit = fields.Integer(
        string="Website Page Limit",
        help="Maximum number of pages this user can create. If 0, the global limit is used.",
        prefetch="user_websites",
    )

    privacy_show_in_directory = fields.Boolean(
        string="Listed in Public Directory",
        help="Members are listed in the public community directory by default. Uncheck to opt out; "
        "a link to this user's website then no longer appears there.",
        default=True,
    )

    # [@ANCHOR: user_websites:gdpr_erasure_pending_field]
    # Set by `_gdpr_erasure_run` before the account is deactivated and cleared when the whole erasure chain has finished.
    gdpr_erasure_pending = fields.Boolean(
        string="GDPR Erasure Unfinished",
        help="The member asked for erasure and the erasure chain has not finished yet; a cron re-runs it.",
        default=False,
        copy=False,
        index=True,
        prefetch="user_websites",
    )

    # [@ANCHOR: user_websites:gdpr_erasure_attempts_field]
    # Failed runs of the erasure chain since the last success; the cron stops at GDPR_ERASURE_MAX_ATTEMPTS and a pager
    # incident says so. An operator who fixed the cause sets it back to 0 and the cron picks the member up again.
    gdpr_erasure_attempts = fields.Integer(
        string="GDPR Erasure Failed Attempts",
        default=0,
        copy=False,
        prefetch="user_websites",
    )

    # --- Inverse Relationships (Bidirectional Integrity) ---
    appeal_ids = fields.One2many(
        "content.violation.appeal", "user_id", string="Moderation Appeals"
    )

    # --- Odoo 19 Constraint Syntax ---

    _website_slug_unique = models.Constraint("UNIQUE(website_slug)", "The Website Slug must be unique!")

    # [@ANCHOR: user_websites:COMM_is_admin]
    def _is_admin(self):
        """Helper to check if the user has administration rights."""
        return super()._is_admin() or self.has_group(
            "user_websites.group_user_websites_administrator"
        ) or self.has_group("base.group_system")

    @api.model
    @distributed_cache()
    # [@ANCHOR: user_websites:COMM_get_user_id_by_slug]
    def _get_user_id_by_slug(self, slug, override_svc_uid=None):
        if not slug:
            return False
        # ADR-0001 / Zero-Sudo: Use direct SQL to resolve the slug to an ID.
        # This prevents AccessError loops in public routes and avoids
        # transaction isolation issues in HttpCase tests.
        # It is safe because it only returns the ID; the caller must still
        # use the ORM to browse and read the record, which enforces ACLs.

        # We must flush the ORM cache first, otherwise test records created
        # in setUp() (which do not auto-commit) will be invisible to this raw SQL query.
        self.env.flush_all()
        self.env.cr.execute(
            "SELECT res_id FROM user_websites_content_routing_view WHERE website_slug = %s AND res_model = 'res.users' LIMIT 1", (slug,)
        )
        row = self.env.cr.fetchone()
        return row[0] if row else False

    # [@ANCHOR: user_websites:COMM_res_users_create]
    @api.model_create_multi
    def create(self, vals_list):
        no_name_slug = False
        for vals in vals_list:
            if "website_slug" in vals and not vals["website_slug"]:
                vals["website_slug"] = False
            no_name_slug |= self._apply_slug_policy(None, vals)

        if no_name_slug:
            self = self.with_context(edge_routing_no_name_slug=True)
        return super(ResUsers, self).create(vals_list)

    # --- Slug policy (one site per member) ---
    # [@ANCHOR: user_websites:COMM_res_users_slug_policy]
    # Verified by [@ANCHOR: test_site_slug_one_site]

    # [@ANCHOR: user_websites:fn_users_slug_identity_fields]
    def _slug_identity_fields(self):
        """Field names the "callsign" slug policy builds the slug from. A deployment that sets the
        policy extends this (hams.com: callsign); open source has none, so the policy is inert there."""
        return ()

    # [@ANCHOR: user_websites:fn_users_slug_identity]
    def _slug_identity(self, vals=None):
        """The text the "callsign" policy slugifies (a callsign), from `vals` if they carry it, else
        from this record. False when the member has none."""
        return False

    # [@ANCHOR: user_websites:fn_users_apply_slug_policy]
    def _apply_slug_policy(self, record, vals):
        """Under the "callsign" policy a member has exactly one site address: the slug of their
        callsign (K6BP -> k6bp, K6BP/P -> k6bp-p). Rewrites vals in place. Returns True when the
        caller must stop the mixin deriving a slug from the NAME (no callsign yet: no site until
        one is on file). Never touches service accounts, never clears an existing slug, and an
        explicit slug for a member with no callsign is the caller's deliberate choice and is kept."""
        if site_slug.slug_policy(self.env) != site_slug.POLICY_CALLSIGN:
            return False
        if vals.get("is_service_account") or site_slug.is_service_account(self.env, record):
            return False
        touches = "website_slug" in vals or any(f in vals for f in self._slug_identity_fields())
        identity = (record or self)._slug_identity(vals)
        if identity:
            if touches:
                slug = slugify(identity)
                if slug:
                    site_slug.assert_slug_free(self.env, slug, record)
                    vals["website_slug"] = slug
            return False
        if "website_slug" in vals:
            return False
        return record is None or not site_slug.current_slug(self.env, record)

    # [@ANCHOR: user_websites:res_users_unlink_runs_cleanup]
    # Verified by [@ANCHOR: user_websites:test_user_delete_runs_page_and_post_cleanup]
    def unlink(self):
        """Deleting a user outright cascades their pages, blog posts and blogs inside Postgres, which skips
        their unlink() (Cloudflare purge, cache invalidation). So they are unlinked through the ORM first, as the
        user-websites service account: posts, then pages, then blogs (a blog owns posts). Each record is isolated in a
        savepoint: one that fails is logged and left to the cascade, so it never blocks the delete."""
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid("user_websites.user_websites_service_account")
        env = self.with_user(svc_uid).env
        posts, pages, blogs = (
            env[model].with_context(active_test=False).search([("owner_user_id", "in", self.ids)])
            for model in ("blog.post", "website.page", "blog.blog")
        )
        for model, owned in (("blog.post", posts), ("website.page", pages), ("blog.blog", blogs)):
            for record in owned:
                try:
                    with self.env.cr.savepoint():
                        record.unlink()
                except Exception as e:  # audit-ignore-catch-all: one failing cleanup must not block the user delete; logged below.
                    _logger.error("user_websites: cleanup of %s id %s failed while deleting its owner: %s", model, record.id, e)
        return super().unlink()

    # [@ANCHOR: user_websites:COMM_res_users_write]
    def write(self, vals):
        # Cheap test first: res.users.write runs on every login, and only these keys can matter.
        if (
            ({"website_slug", "name"} | set(self._slug_identity_fields())) & set(vals)
            and not self.env.context.get("slug_policy_done")
            and site_slug.slug_policy(self.env) == site_slug.POLICY_CALLSIGN
        ):
            if len(self) > 1 and ("website_slug" in vals or any(f in vals for f in self._slug_identity_fields())):
                for record in self:
                    record.with_context(slug_policy_done=True).write(dict(vals))
                return True
            if len(self) == 1:
                vals = dict(vals)
                if self._apply_slug_policy(self, vals):
                    self = self.with_context(edge_routing_no_name_slug=True)
        old_slugs = {}
        if "website_slug" in vals:
            old_slugs = {
                user.id: user.website_slug for user in self if user.website_slug
            }

        try:
            if "website_slug" in vals and not vals["website_slug"]:
                vals["website_slug"] = False
            with self.env.cr.savepoint():
                result = super(ResUsers, self).write(vals)
        except IntegrityError as e:
            # Same handling as user_websites_groups.py's write():
            # Catching every IntegrityError from the whole write(),
            # not just website_slug ones, and always re-raising the same
            # "slug must be unique" message would mislabel unrelated
            # constraint failures (e.g. a bad FK) as a slug problem. Only
            # relabel when the violated constraint is actually one of the
            # website_slug constraints declared on `edge.routing.mixin`.
            # e is a psycopg2.IntegrityError: .diag and .diag.constraint_name
            # are always present on it (constraint_name is None, not
            # missing, when not applicable) -- no getattr() defaulting needed.
            constraint_name = e.diag.constraint_name or ""
            if "website_slug" in constraint_name:
                raise ValidationError(_("The Website Slug must be unique and valid."))
            raise

        # --- Slug-resolution cache invalidation ---
        # _get_user_id_by_slug() is @distributed_cache()-decorated: an
        # unbounded-lifetime L1 process cache consulted before Redis's own
        # 24h TTL. Its answer is the content routing view's answer, which
        # depends on exactly these five columns (see
        # [@ANCHOR: user_websites:COMM_content_routing_view_init]). Nothing
        # invalidated that cache when any of them changed.
        #
        # The function's own claim records this as latent
        # ("no production caller today"), based on hams_open only.
        # hams_com's public logbook and profile widget routes call it on
        # every request, so each gap is live:
        #
        #  * a slug rename left old_slug -> old_user_id cached. write()
        #    below creates a 301 for the old slug, but the redirect only
        #    covers page-serving URLs -- the widget routes resolve the raw
        #    slug directly. Once the freed slug was claimed by a DIFFERENT
        #    user, visitors saw the wrong person's logbook for up to 24h.
        #  * a suspension, an archival, or a service-account promotion
        #    removes the row from the view, but a worker that had already
        #    resolved the slug kept serving the id -- the same "an admin
        #    believes the account is locked down and it is not" shape
        #    zero_sudo's own is_service_account write() fixed for
        #    ir.http._is_service_account_cached.
        #  * reconcile_website_eligibility() flips website_ineligible (a
        #    member who stops meeting the site-eligibility gaps); the view
        #    drops the row, but a worker that had resolved the slug kept
        #    serving the id to the logbook and profile routes until the
        #    cache entry expired.
        #
        # Placed after a successful super().write() (not before, and not on
        # vals alone) so a write that the ACLs rejected, or that a later
        # IntegrityError rolled back, never evicts a still-valid entry --
        # matching the two blocks below, and notify_model_invalidation()'s
        # own postcommit deferral.
        if any(
            field in vals
            for field in (
                "website_slug",
                "active",
                "is_suspended_from_websites",
                "is_service_account",
                "website_ineligible",
            )
        ):
            notify_model_invalidation(self.env, "res.users")

        # WebsitePage._get_page_id_by_url() is a second @distributed_cache()
        # consumer of the suspension flag: it checks
        # owner_user_id.is_suspended_from_websites at cache-POPULATION time,
        # so a page id resolved before a suspension keeps being served by
        # that worker until something evicts it. action_suspend_user_websites()
        # / action_pardon_user_websites() evict it themselves, but a direct
        # field write (an admin view, an import, a future moderation flow)
        # did not. Doing it here, on the field write itself, closes that for
        # every caller.
        if "is_suspended_from_websites" in vals:
            notify_model_invalidation(self.env, "website.page")

        # --- Content Lifecycle Policy ---
        # Adversarial security review, 2026-09-09: this block used to run
        # BEFORE super().write(vals) above, i.e. before the access-controlled
        # write that actually applies (or rejects) the deactivation. Scheduling
        # the postcommit unpublish job -- or, in test mode, unpublishing
        # synchronously with service-account-elevated privileges -- based
        # merely on the REQUESTED vals let a caller trigger real content
        # takedown for a user whose "active": False write never actually
        # succeeded: `Cursor.postcommit` is transaction-scoped, not
        # call-scoped, so any code elsewhere in the same request that caught
        # the resulting AccessError and let the overall transaction commit
        # anyway (a common batch/cron "skip records I can't touch" pattern)
        # would still fire the queued unpublish for content whose owner was
        # never actually deactivated. The test-mode synchronous branch was
        # worse: it ran immediately, with no savepoint of its own, so even a
        # locally-caught AccessError from the write below left the just-run
        # unpublish in place. Moving this block after a *successful*
        # super().write() ties the side effect to the authorized outcome, not
        # the request -- matching the "301 Redirect Automation" block below,
        # which already only runs once the write has taken effect.
        if "active" in vals and not vals["active"]:
            users_to_archive = self.ids
            is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
            if not is_test:
                db_name = self.env.cr.dbname
                self.env.cr.postcommit.add(
                    lambda: BACKGROUND_EXECUTOR.submit(
                        _async_unpublish_content, db_name, users_to_archive
                    )
                )
            else:
                try:
                    with self.env.cr.savepoint():
                        env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
                            "user_websites.user_websites_service_account"
                        )
                except (AccessError, psycopg2.Error) as e:
                    if "not found" in str(e).lower():
                        env_svc = self.env
                    else:
                        raise
                while True:
                    pages = env_svc["website.page"].search(
                        [
                            ("owner_user_id", "in", users_to_archive),
                            ("website_published", "=", True),
                        ],
                        limit=5000,
                    )
                    if not pages:
                        break
                    pages.write({"website_published": False})
                while True:
                    posts = env_svc["blog.post"].search(
                        [
                            ("owner_user_id", "in", users_to_archive),
                            ("is_published", "=", True),
                        ],
                        limit=5000,
                    )
                    if not posts:
                        break
                    posts.write({"is_published": False})

                while True:
                    blogs = env_svc["blog.blog"].search(
                        [("owner_user_id", "in", users_to_archive)], limit=5000
                    )
                    if not blogs:
                        break
                    blogs.write({"active": False})
                    if len(blogs) < 5000:
                        break

        # --- 301 Redirect Automation ---
        if "website_slug" in vals:
            try:
                with self.env.cr.savepoint():
                    env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
                        "user_websites.user_websites_service_account"
                    )
                    redirect_env = env_svc["website.rewrite"]
            except (AccessError, psycopg2.Error) as e:
                if "not found" in str(e).lower():
                    env_svc = self.env
                    redirect_env = env_svc["website.rewrite"]
                else:
                    raise

            user_ids = self.ids
            blog_post_counts = {}
            if user_ids:
                blog_posts = env_svc["blog.post"]._read_group(
                    [("owner_user_id", "in", user_ids)],
                    ["owner_user_id"],
                    ["__count"],
                )
                for owner, count in blog_posts:
                    blog_post_counts[owner.id] = count

            for user in self:
                old_slug = old_slugs.get(user.id)
                new_slug = user.website_slug
                if old_slug and new_slug and old_slug != new_slug:
                    site_slug.rehome_site(self.env, "owner_user_id", user.id, old_slug, new_slug)
                    redirects = [
                        {
                            "name": f"Redirect {old_slug} to {new_slug}",
                            "url_from": f"/{old_slug}",
                            "url_to": f"/{new_slug}",
                            "redirect_type": "301",
                            "website_id": False,
                        }
                    ]
                    if blog_post_counts.get(user.id, 0) > 0:
                        redirects.append(
                            {
                                "name": f"Redirect {old_slug} blog to {new_slug} blog",
                                "url_from": f"/{old_slug}/blog",
                                "url_to": f"/{new_slug}/blog",
                                "redirect_type": "301",
                                "website_id": False,
                            }
                        )
                    redirect_env.create(redirects)

        return result

    # --- Business & GDPR Extensible Methods ---

    # [@ANCHOR: user_websites:COMM_get_page_limit]
    def _get_page_limit(self):
        self.ensure_one()
        limit = self.website_page_limit
        if not limit or limit <= 0:
            limit = self.env["zero_sudo.security.utils"]._get_system_param(
                "user_websites.global_website_page_limit", 100
            )
        return int(limit)

    # Adversarial security review, 2026-09-03: website.page enforces
    # _get_page_limit() on create() (website_page.py, [@ANCHOR:
    # website_page_quota_check]); blog.blog/blog.post had no equivalent at
    # all -- any authenticated user could create unbounded numbers of
    # either via direct RPC, each blog.post create also enqueuing a real
    # Cloudflare cache-purge and a distributed cache-invalidation notify, a
    # straightforward reachable-by-any-user resource-exhaustion gap.
    # Separate, smaller default limits since a real user typically needs
    # very few blogs but may reasonably write many posts within them.
    # [@ANCHOR: user_websites:COMM_get_blog_limit]
    def _get_blog_limit(self):
        self.ensure_one()
        return int(
            self.env["zero_sudo.security.utils"]._get_system_param(
                "user_websites.global_blog_limit", 5
            )
        )

    # [@ANCHOR: user_websites:COMM_get_blog_post_limit]
    def _get_blog_post_limit(self):
        self.ensure_one()
        return int(
            self.env["zero_sudo.security.utils"]._get_system_param(
                "user_websites.global_blog_post_limit", 500
            )
        )

    # [@ANCHOR: user_websites:COMM_get_gdpr_streamed_keys]
    def _get_gdpr_streamed_keys(self):
        """
        Returns a dictionary mapping JSON keys to generator functions.
        Used for streaming massive datasets (like QSOs) directly to the HTTP
        response to prevent OOM crashes during JSON serialization.
        """
        self.ensure_one()
        user_id = self.id
        partner_id = self.partner_id.id
        db_name = self.env.cr.dbname
        # The member's own posts, and the posts they wrote on a group's blog (the group owns those; author_id is the writer).
        post_domain = [
            "|",
            ("owner_user_id", "=", user_id),
            "&",
            ("user_websites_group_id", "!=", False),
            ("author_id", "=", partner_id),
        ]

        is_test = self.env["zero_sudo.security.utils"]._is_test_mode()

        if is_test:
            env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
                "user_websites.user_websites_service_account"
            )
            pages_batch = env_svc["website.page"].with_context(active_test=False).search(
                [("owner_user_id", "=", user_id)], limit=10000
            )
            pages_data = [
                {"name": p.name, "url": p.url, "content": p.arch} for p in pages_batch
            ]

            blogs_batch = env_svc["blog.post"].with_context(active_test=False).search(post_domain, limit=10000)
            blogs_data = [
                {
                    "name": b.name,
                    "content": b.content,
                    "published_date": str(b.post_date),
                }
                for b in blogs_batch
            ]

            reports_batch = env_svc["content.violation.report"].search(
                [("reported_by_user_id", "=", user_id)], limit=10000
            )
            reports_data = [
                {
                    "target_url": r.target_url,
                    "description": r.description,
                    "status": r.state,
                    "submitted_date": str(r.create_date),
                }
                for r in reports_batch
            ]

            appeals_batch = env_svc["content.violation.appeal"].search(
                [("user_id", "=", user_id)], limit=10000
            )
            appeals_data = [
                {
                    "reason": a.reason,
                    "status": a.state,
                    "submitted_date": str(a.create_date),
                }
                for a in appeals_batch
            ]

            def generate_pages():
                for item in pages_data:
                    yield item

            def generate_blogs():
                for item in blogs_data:
                    yield item

            def generate_reports():
                for item in reports_data:
                    yield item

            def generate_appeals():
                for item in appeals_data:
                    yield item

        else:

            def generate_pages():
                last_id = 0
                while True:
                    with Registry(db_name).cursor() as cr:
                        cr.execute(
                            "SELECT id FROM res_users WHERE login = 'sys_provisioner'"
                        )
                        row = cr.fetchone()
                        if not row:
                            raise ValueError("sys_provisioner missing")
                        svc_id = row[0]
                        env = odoo.api.Environment(cr, svc_id, {})
                        env_svc = env["zero_sudo.security.utils"]._get_service_env(
                            "user_websites.user_websites_service_account"
                        )
                        batch = env_svc["website.page"].with_context(active_test=False).search(
                            [("owner_user_id", "=", user_id), ("id", ">", last_id)], limit=1000, order="id asc"
                        )
                        items = [
                            {"name": p.name, "url": p.url, "content": p.arch}
                            for p in batch
                        ]
                        if batch:
                            last_id = batch[-1].id
                    if not items:
                        break
                    for item in items:
                        yield item
                    if len(items) < 1000:
                        break

            def generate_blogs():
                last_id = 0
                while True:
                    with Registry(db_name).cursor() as cr:
                        cr.execute(
                            "SELECT id FROM res_users WHERE login = 'sys_provisioner'"
                        )
                        row = cr.fetchone()
                        if not row:
                            raise ValueError("sys_provisioner missing")
                        svc_id = row[0]
                        env = odoo.api.Environment(cr, svc_id, {})
                        env_svc = env["zero_sudo.security.utils"]._get_service_env(
                            "user_websites.user_websites_service_account"
                        )
                        batch = env_svc["blog.post"].with_context(active_test=False).search(
                            post_domain + [("id", ">", last_id)], limit=1000, order="id asc"
                        )
                        items = [
                            {
                                "name": b.name,
                                "content": b.content,
                                "published_date": str(b.post_date),
                            }
                            for b in batch
                        ]
                        if batch:
                            last_id = batch[-1].id
                    if not items:
                        break
                    for item in items:
                        yield item
                    if len(items) < 1000:
                        break

            def generate_reports():
                last_id = 0
                while True:
                    with Registry(db_name).cursor() as cr:
                        cr.execute(
                            "SELECT id FROM res_users WHERE login = 'sys_provisioner'"
                        )
                        row = cr.fetchone()
                        if not row:
                            raise ValueError("sys_provisioner missing")
                        svc_id = row[0]
                        env = odoo.api.Environment(cr, svc_id, {})
                        env_svc = env["zero_sudo.security.utils"]._get_service_env(
                            "user_websites.user_websites_service_account"
                        )
                        batch = env_svc["content.violation.report"].search(
                            [("reported_by_user_id", "=", user_id), ("id", ">", last_id)],
                            limit=1000,
                            order="id asc",
                        )
                        items = [
                            {
                                "target_url": r.target_url,
                                "description": r.description,
                                "status": r.state,
                                "submitted_date": str(r.create_date),
                            }
                            for r in batch
                        ]
                        if batch:
                            last_id = batch[-1].id
                    if not items:
                        break
                    for item in items:
                        yield item
                    if len(items) < 1000:
                        break

            def generate_appeals():
                last_id = 0
                while True:
                    with Registry(db_name).cursor() as cr:
                        cr.execute(
                            "SELECT id FROM res_users WHERE login = 'sys_provisioner'"
                        )
                        row = cr.fetchone()
                        if not row:
                            raise ValueError("sys_provisioner missing")
                        svc_id = row[0]
                        env = odoo.api.Environment(cr, svc_id, {})
                        env_svc = env["zero_sudo.security.utils"]._get_service_env(
                            "user_websites.user_websites_service_account"
                        )
                        batch = env_svc["content.violation.appeal"].search(
                            [("user_id", "=", user_id), ("id", ">", last_id)], limit=1000, order="id asc"
                        )
                        items = [
                            {
                                "reason": a.reason,
                                "status": a.state,
                                "submitted_date": str(a.create_date),
                            }
                            for a in batch
                        ]
                        if batch:
                            last_id = batch[-1].id
                    if not items:
                        break
                    for item in items:
                        yield item
                    if len(items) < 1000:
                        break

        mro = self.__class__.__mro__
        _ = mro.index(ResUsers) + 1
        res = super()._get_gdpr_streamed_keys()
        res.update(
            {
                "pages": generate_pages,
                "blog_posts": generate_blogs,
                "submitted_reports": generate_reports,
                "appeals": generate_appeals,
            }
        )
        return res

    def _get_gdpr_export_data(self):
        # [@ANCHOR: res_users_gdpr_export]

        # # Verified by [@ANCHOR: test_gdpr_export_hook]
        """
        Packages all the user's data and content into a dictionary so they can download it.
        """
        self.ensure_one()
        
        res = super()._get_gdpr_export_data()

        if "user" not in res:
            res["user"] = {}

        res["user"].update({
            "name": self.name,
            "email": self.email,
            "website_slug": self.website_slug if self.website_slug else False,
        })
        return res

    # [@ANCHOR: user_websites:gdpr_store_erasure_choices]
    # Verified by [@ANCHOR: user_websites:test_erasure_form_choices_reach_the_hook]
    def _gdpr_store_erasure_choices(self, choices):
        """Hook: called by /my/privacy/delete_content with the posted form fields (a dict of strings) BEFORE the erasure
        runs, so a module that adds a question to the erasure form (for example what to do with a member's forum
        posts) can store the answer on the account for its `_execute_gdpr_erasure` to read, also when the cron resumes
        the erasure later. Nothing here: the base erasure asks nothing."""
        self.ensure_one()

    # [@ANCHOR: user_websites:gdpr_erasure_run]
    # Verified by [@ANCHOR: user_websites:test_gdpr_erasure_run_marks_and_resumes]
    def _gdpr_erasure_run(self):
        """Run the whole erasure chain for one member and say whether it finished.

        The marker and the deactivation are committed first (outside test mode), because the chain commits its
        batches as it goes: a hook that fails later must not leave a deactivated account that nobody retries. On a
        failure the uncommitted part is rolled back, the marker stays and `_cron_resume_gdpr_erasure` runs the
        chain again (every hook is idempotent). Returns True when the chain finished, False when it is pending.
        """
        self.ensure_one()
        env_svc = self.env["zero_sudo.security.utils"]._get_service_env("zero_sudo.gdpr_service_internal")
        is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
        self.with_env(env_svc).write({"active": False, "gdpr_erasure_pending": True})
        if not is_test:
            self.env.cr.commit()
        try:
            self._execute_gdpr_erasure()
        except Exception:  # audit-ignore-catch-all
            _logger.exception("GDPR erasure of user %s did not finish; the cron will resume it", self.id)
            if not is_test:
                self.env.cr.rollback()
            self._note_gdpr_erasure_failure(env_svc, is_test)
            return False
        self.with_env(env_svc).write({"gdpr_erasure_pending": False, "gdpr_erasure_attempts": 0})
        return True

    # [@ANCHOR: user_websites:gdpr_note_erasure_failure]
    # Verified by [@ANCHOR: user_websites:test_gdpr_erasure_run_marks_and_resumes]
    def _note_gdpr_erasure_failure(self, env_svc, is_test):
        """Count a failed run (committed, so it survives the rollback) and page once when the cron gives up on the member."""
        attempts = self.with_env(env_svc).gdpr_erasure_attempts + 1
        self.with_env(env_svc).write({"gdpr_erasure_attempts": attempts})
        if not is_test:
            self.env.cr.commit()
        if attempts == GDPR_ERASURE_MAX_ATTEMPTS:
            _report_unpublish_failure(
                self.env,
                f"The GDPR erasure of user {self.id} failed {attempts} times; the cron has stopped retrying it. "
                "The account is deactivated and its marker is set. Fix the cause, then set gdpr_erasure_attempts to 0.",
                source=f"user_websites:gdpr_erasure:{self.id}",
            )

    # [@ANCHOR: user_websites:cron_resume_gdpr_erasure]
    # Verified by [@ANCHOR: user_websites:test_gdpr_erasure_run_marks_and_resumes]
    @api.model
    def _cron_resume_gdpr_erasure(self):
        """Run the erasure chain again for every member whose erasure did not finish."""
        env_svc = self.env["zero_sudo.security.utils"]._get_service_env("zero_sudo.gdpr_service_internal")
        pending = env_svc["res.users"].with_context(active_test=False).search(
            [("gdpr_erasure_pending", "=", True), ("gdpr_erasure_attempts", "<", GDPR_ERASURE_MAX_ATTEMPTS)]
        )
        is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
        for user in pending:
            if user._gdpr_erasure_run() and not is_test:
                self.env.cr.commit()

    def _execute_gdpr_erasure(self):
        """
        Permanently deletes all content created by the user to comply with GDPR.
        """
        self.ensure_one()
        env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
            "zero_sudo.gdpr_service_internal"
        )

        # The batches below commit as they go, so a failure part way must not leave a half-erased account that is still
        # active: the account is deactivated first, before any content is erased.
        self.with_env(env_svc).write({"active": False})

        # [@ANCHOR: gdpr_sudo_erasure]

        # # Verified by [@ANCHOR: test_gdpr_erasure_pages]

        # # Verified by [@ANCHOR: test_gdpr_erasure_posts]

        # Adversarial security review, 2026-09-09: the three searches below
        # used to run as `self.env` (the CALLER's own permissions) while the
        # matching unlink() already used `env_svc` (the elevated service
        # account) -- an inconsistent trust boundary compared to this same
        # file's own established Service Account Pattern (`_async_unpublish_
        # content` above searches AND writes via env_svc). Per compliance's
        # own test contract (test_execute_gdpr_erasure_uses_the_service_
        # account_not_the_caller, compliance/tests/test_gdpr_base.py), this
        # method must "succeed even when called by a low-privilege user" --
        # but website_page_group_rule/blog_post_group_rule only grant a
        # caller visibility into pages/posts owned by groups THEY belong to.
        # A caller who is not a member of the target user's own website
        # group (e.g. an admin-triggered erasure, or any future caller other
        # than the exact self-service `request.env.user._execute_gdpr_
        # erasure()` path) would have the search silently return zero rows,
        # so the `if not pages/posts/blogs: break` fires immediately and the
        # target's real content is never found -- and therefore never
        # erased -- even though env_svc (used only for the unlink) already
        # has full rights to delete it once found. Searching via env_svc
        # closes that gap: enumeration and deletion now share the same,
        # already-scoped-to-owner_user_id, elevated identity.
        # active_test=False: a page, post or blog the member deleted from their site is only archived
        # (owner_delete keeps it), and the erasure must remove those too.
        while True:
            pages = env_svc["website.page"].with_context(active_test=False).search(
                [("owner_user_id", "=", self.id)], limit=5000
            )
            if not pages:
                break
            try:
                with self.env.cr.savepoint():
                    env_svc["website.page"].with_context(active_test=False).browse(pages.ids).unlink()  # audit-ignore-gdpr-hand-rolled-unlink: batched/savepoint-protected for datasets that can run into the thousands, see check_gdpr_erasure_uses_service_utility.py
            except (psycopg2.errors.SerializationFailure, psycopg2.errors.DeadlockDetected):
                # A commit (the background unpublish) landed after this transaction's snapshot, so retrying inside
                # it fails again: end it and retry on a fresh snapshot. In test mode there is nothing to end; the
                # caller records the failure and the cron retries.
                if self.env["zero_sudo.security.utils"]._is_test_mode():
                    raise
                self.env.cr.rollback()
                self.env.invalidate_all()
                time.sleep(0.5)  # audit-ignore-sleep
                continue
            except (KeyError, ValueError) as e:  # audit-ignore-catch-all
                logging.getLogger(__name__).warning(
                    "GDPR erasure concurrent update pages: %s", e
                )
                if (
                    "concurrent update" in str(e).lower()
                    or "serialization" in str(e).lower()
                    or "deadlock" in str(e).lower()
                ):
                    time.sleep(0.5)  # audit-ignore-sleep
                    continue
                raise

            is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
            if not is_test:
                self.env.cr.commit()
            if len(pages) < 5000:
                break
            if not os.environ.get("ODOO_DISABLE_SLEEPS"):
                time.sleep(0.1)  # audit-ignore-sleep

        while True:
            posts = env_svc["blog.post"].with_context(active_test=False).search(
                [("owner_user_id", "=", self.id)], limit=5000
            )
            if not posts:
                break
            try:
                with self.env.cr.savepoint():
                    env_svc["blog.post"].with_context(active_test=False).browse(posts.ids).unlink()  # audit-ignore-gdpr-hand-rolled-unlink: batched/savepoint-protected for datasets that can run into the thousands, see check_gdpr_erasure_uses_service_utility.py
            except (psycopg2.errors.SerializationFailure, psycopg2.errors.DeadlockDetected):
                # A commit (the background unpublish) landed after this transaction's snapshot, so retrying inside
                # it fails again: end it and retry on a fresh snapshot. In test mode there is nothing to end; the
                # caller records the failure and the cron retries.
                if self.env["zero_sudo.security.utils"]._is_test_mode():
                    raise
                self.env.cr.rollback()
                self.env.invalidate_all()
                time.sleep(0.5)  # audit-ignore-sleep
                continue
            except (KeyError, ValueError) as e:  # audit-ignore-catch-all
                logging.getLogger(__name__).warning(
                    "GDPR erasure concurrent update posts: %s", e
                )
                if (
                    "concurrent update" in str(e).lower()
                    or "serialization" in str(e).lower()
                    or "deadlock" in str(e).lower()
                ):
                    time.sleep(0.5)  # audit-ignore-sleep
                    continue
                raise

            is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
            if not is_test:
                self.env.cr.commit()
            if len(posts) < 5000:
                break
            if not os.environ.get("ODOO_DISABLE_SLEEPS"):
                time.sleep(0.1)  # audit-ignore-sleep

        while True:
            blogs = env_svc["blog.blog"].with_context(active_test=False).search(
                [("owner_user_id", "=", self.id)], limit=5000
            )
            if not blogs:
                break
            try:
                with self.env.cr.savepoint():
                    env_svc["blog.blog"].with_context(active_test=False).browse(blogs.ids).unlink()  # audit-ignore-gdpr-hand-rolled-unlink: batched/savepoint-protected for datasets that can run into the thousands, see check_gdpr_erasure_uses_service_utility.py
            except (psycopg2.errors.SerializationFailure, psycopg2.errors.DeadlockDetected):
                # A commit (the background unpublish) landed after this transaction's snapshot, so retrying inside
                # it fails again: end it and retry on a fresh snapshot. In test mode there is nothing to end; the
                # caller records the failure and the cron retries.
                if self.env["zero_sudo.security.utils"]._is_test_mode():
                    raise
                self.env.cr.rollback()
                self.env.invalidate_all()
                time.sleep(0.5)  # audit-ignore-sleep
                continue
            except (KeyError, ValueError) as e:  # audit-ignore-catch-all
                logging.getLogger(__name__).warning(
                    "GDPR erasure concurrent update blogs: %s", e
                )
                if (
                    "concurrent update" in str(e).lower()
                    or "serialization" in str(e).lower()
                    or "deadlock" in str(e).lower()
                ):
                    time.sleep(0.5)  # audit-ignore-sleep
                    continue
                raise

            is_test = self.env["zero_sudo.security.utils"]._is_test_mode()
            if not is_test:
                self.env.cr.commit()
            if len(blogs) < 5000:
                break
            if not os.environ.get("ODOO_DISABLE_SLEEPS"):
                time.sleep(0.1)  # audit-ignore-sleep

        # [@ANCHOR: user_websites:gdpr_erasure_group_post_author]
        # Bruce, 2026-12-02: what a member wrote on a group's blog stays (the group owns it), but the author shown is
        # "Former member": only author_id (and so its stored author_name) changes, nothing else on the post.
        # Verified by [@ANCHOR: user_websites:test_erasure_keeps_group_posts_shown_as_former_member]
        former = self.env.ref("user_websites.partner_former_member")
        group_posts = env_svc["blog.post"].with_context(active_test=False).search(
            [("author_id", "=", self.with_env(env_svc).partner_id.id), ("user_websites_group_id", "!=", False)]
        )
        if group_posts:
            # The GDPR service account may unlink posts but not write them; the provisioning account may.
            provisioner = self.env["zero_sudo.security.utils"]._get_service_uid("user_websites.user_websites_service_account")
            group_posts.with_user(provisioner).write({"author_id": former.id})

        # Images the member uploaded with the site editor (controllers/owner_site.py): at most
        # MAX_IMAGES_PER_SITE per account, so one batch.
        images = env_svc["ir.attachment"].search(
            [
                ("res_model", "=", "res.users"),
                ("res_id", "=", self.id),
                ("description", "=", "user_websites site image"),
            ],
            limit=500,
        )
        images.unlink()  # audit-ignore-gdpr-hand-rolled-unlink: bounded at 100 rows per account by the upload limit

        # ADR-0001: All service account mutations must include appropriate context
        self.with_env(env_svc).write({"privacy_show_in_directory": False})

        # Enforce strict contract, let missing methods fail loudly if expected
        super()._execute_gdpr_erasure()
