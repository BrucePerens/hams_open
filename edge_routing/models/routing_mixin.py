# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# License: AGPL-3.0

from odoo import models, fields, api, _
from odoo.exceptions import ValidationError, UserError
from odoo.addons.edge_routing.utils import slugify, reserved_slug_words
from odoo.addons.distributed_redis_cache.redis_cache import (
    distributed_cache,
)

from psycopg2 import sql as psql

import logging

_logger = logging.getLogger(__name__)


# [@ANCHOR: edge_routing_routing_mixin_edge_routing_mixin]
class EdgeRoutingMixin(models.AbstractModel):
    _name = "edge.routing.mixin"
    _description = "Edge Routing Mixin"
    name = fields.Char(string="Name", default=lambda self: self._description)

    website_slug = fields.Char(
        string="Website Slug",
        index="trigram",
        help="The URL-friendly identifier for the site. Alphanumeric and hyphens only.",
    )

    _website_slug_unique = models.Constraint("EXCLUDE (website_slug WITH =) WHERE (website_slug != '')", "The Website Slug must be unique!")

    _website_slug_format = models.Constraint("CHECK(website_slug IS NULL OR website_slug = '' OR website_slug ~ '^[a-z0-9\\-]+$')", 'The Website Slug can only contain lowercase letters, numbers, and hyphens.')

    # [@ANCHOR: edge_routing:COMM_check_reserved_slugs]
    @api.constrains("website_slug")
    def _check_reserved_slugs(self):
        for record in self:
            if record.website_slug and record.website_slug in reserved_slug_words(self.env):
                raise ValidationError(
                    _("The slug '%s' is reserved and cannot be used.")
                    % record.website_slug
                )

    # [@ANCHOR: edge_routing:COMM_get_routing_models]
    @api.model
    def _get_routing_models(self):
        """Returns the list of models that share the global vanity URL namespace."""
        models = []
        for model_name, model_class in self.env.registry.items():
            if issubclass(model_class, type(self.env['edge.routing.mixin'])) and model_name != 'edge.routing.mixin':
                models.append(model_name)
        return models

    # [@ANCHOR: edge_routing:COMM_check_slug_collision]
    def _check_slug_collision(self, slug, existing_slugs):
        """Extracted as its own method so slug-exhaustion tests can force a
        permanent collision by mocking this instead of the DB-backed
        existing_slugs set itself."""
        return slug in existing_slugs

    # [@ANCHOR: edge_routing:COMM_mixin_generate_unique_slug]
    def _generate_unique_slug(self, base_string, record_id=False, forbidden_slugs=None):
        """
        Generates a URL-safe, globally unique slug. Cross-references reserved routes
        and all models that implement edge.routing.mixin.
        """
        if not base_string:
            return ""

        base_slug = slugify(base_string)
        
        routing_model_names = self._get_routing_models()
        existing_slugs = set(reserved_slug_words(self.env))
        if forbidden_slugs:
            existing_slugs.update(forbidden_slugs)

        if self.env.registry.loaded:
            self.env.cr.execute("SELECT 1 FROM ir_model_data WHERE module=%s AND name=%s", ('edge_routing', 'edge_routing_service_account'))  # Tested by [@ANCHOR: test_edge_routing_service_account_sql_check]
            if self.env.cr.fetchone():
                try:
                    with self.env.cr.savepoint():
                        env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
                            "edge_routing.edge_routing_service_account"
                        )
                except Exception as e:  # audit-ignore-catch-all
                    # _get_service_env() raises
                    # AccessError (not KeyError/ValueError) on a bad xml_id,
                    # plus a possible psycopg2 error from the SQL-backed uid
                    # lookup -- a narrower except would make this fallback
                    # miss a real resolution failure.
                    _logger.warning("Error: %s", e)
                    env_svc = self.env
            else:
                env_svc = self.env
        else:
            env_svc = self.env

        def read_slugs(operator, value):
            found = set()
            for model_name in routing_model_names:
                domain = [("website_slug", operator, value)]
                if record_id and model_name == self._name:
                    domain.append(("id", "!=", record_id))

                try:
                    env_target = env_svc[model_name]
                except (KeyError, ValueError) as e:  # audit-ignore-catch-all
                    _logger.warning("Error: %s", e)
                    env_target = self.env[model_name]

                rows = env_target.with_context(active_test=False).search_read(domain, ["website_slug"])
                found.update(r["website_slug"] for r in rows if r.get("website_slug"))
            return found

        existing_slugs.update(read_slugs("=like", f"{base_slug}%"))

        slug = base_slug
        counter = 1
        max_retries = 1000

        while True:
            if counter > max_retries:
                raise ValidationError(
                    _("Unable to generate a unique website slug after %s attempts.")
                    % max_retries
                )

            if not self._check_slug_collision(slug, existing_slugs):
                lock_hash = self.env[
                    "zero_sudo.security.utils"
                ]._get_deterministic_hash(slug)
                self.env.cr.execute(
                    "SELECT pg_try_advisory_xact_lock(%s)", (lock_hash,)
                )
                lock_acquired = self.env.cr.fetchone()[0]
                # A transaction that committed between the read above and
                # this lock holds the slug without the lock: read it again.
                if lock_acquired and not read_slugs("=", slug):
                    return slug

            slug = f"{base_slug}-{counter}"
            counter += 1

    # [@ANCHOR: edge_routing:COMM_mixin_get_record_by_slug]
    # (real coverage: see edge_routing:COMM_mixin_get_record_by_slug's own claim)
    # # Verified by [@ANCHOR: user_websites:test_group_site_routing]
    @api.private
    @api.model
    @distributed_cache()
    def get_record_by_slug(self, slug):
        """
        High-performance RAM cache for slug resolution.
        Prevents full DB queries on every public profile view.
        """
        if not slug:
            return False
        slug = str(slug).lower()

        # This method has no leading underscore, so without @api.private it
        # would be directly callable via /web/dataset/call_kw by any
        # authenticated session (the decorator above closes that: only
        # Python callers reach it now). It still takes no caller-supplied `override_svc_uid`:
        # self.with_user(override_svc_uid).env with zero validation
        # would let any authenticated caller pick an arbitrary uid (real
        # service account or not) to run this search as, bypassing whatever
        # ir.rule scoping would normally apply to them. No real
        # caller anywhere in the codebase (Python or tests) ever passed this
        # parameter -- every actual call site relies on the default
        # service-account resolution below -- so omitting it entirely
        # closes the gap with no loss of real functionality, matching
        # cloudflare.waf.ban_ip(), which has no such parameter either.
        if self.env.registry.loaded:
            self.env.cr.execute("SELECT 1 FROM ir_model_data WHERE module=%s AND name=%s", ('edge_routing', 'edge_routing_service_account'))  # Tested by [@ANCHOR: test_edge_routing_service_account_sql_check]
            if self.env.cr.fetchone():
                try:
                    with self.env.cr.savepoint():
                        target_env = self.env["zero_sudo.security.utils"]._get_service_env(
                            "edge_routing.edge_routing_service_account"
                        )
                except Exception as e:  # audit-ignore-catch-all
                    # _get_service_env() raises
                    # AccessError (not KeyError/ValueError) on a bad
                    # xml_id, plus a possible psycopg2 error from the
                    # SQL-backed uid lookup -- a narrower except would
                    # make this fallback miss a real resolution failure.
                    _logger.warning("Failed to get service env: %s", e)
                    target_env = self.env
            else:
                target_env = self.env
        else:
            target_env = self.env

        # The domain uses plain `=`, not `=ilike`.
        # Odoo's `=ilike` (unlike bare `ilike`) passes its operand through
        # to SQL `ILIKE` verbatim, with NO wildcard-wrapping AND NO
        # escaping of `%`/`_` (confirmed directly against
        # odoo/orm/fields.py's `condition_to_sql`: `need_wildcard = '=' not
        # in operator`, so for `=ilike` the raw value becomes the pattern
        # as-is). `slug` here is attacker/visitor-controlled (a raw URL
        # path segment) -- a request for `/a%/blog` sets `slug = "a%"`,
        # which becomes `ILIKE 'a%'`, matching ANY record whose
        # `website_slug` starts with "a" instead of failing to find an
        # exact match, letting a visitor land on -- or probe for the
        # existence of -- a slug that isn't the one they typed (`_` is
        # similarly a single-character wildcard). Plain `=` is safe
        # here specifically because `website_slug`
        # is DB-constrained to `^[a-z0-9\-]+$` (see this mixin's own
        # `_website_slug_format` CHECK constraint) and `slug` is already
        # lowercased above -- no legitimate stored value can differ from
        # `slug` only by case or contain `%`/`_`, so `=` and `=ilike`
        # return identical results for every real slug, and `=` closes the
        # wildcard-injection surface entirely.
        record = (
            target_env[self._name]
            .with_context(active_test=False)
            .search([("website_slug", "=", slug)], limit=1)
        )
        return record.id if record else False

    # [@ANCHOR: edge_routing:COMM_mixin_create]
    @api.model_create_multi
    def create(self, vals_list):
        assigned_slugs = set()
        for vals in vals_list:
            if vals.get("website_slug"):
                slug_to_check = slugify(vals["website_slug"])
                if slug_to_check in reserved_slug_words(self.env):
                    raise ValidationError(_("The slug '%s' is reserved and cannot be used.") % vals["website_slug"])
                vals["website_slug"] = self._generate_unique_slug(vals["website_slug"], forbidden_slugs=assigned_slugs)
                assigned_slugs.add(vals["website_slug"])
            elif vals.get("name") and not self.env.context.get("edge_routing_no_name_slug"):
                vals["website_slug"] = self._generate_unique_slug(vals["name"], forbidden_slugs=assigned_slugs)
                assigned_slugs.add(vals["website_slug"])
        records = super().create(vals_list)
        # get_record_by_slug() caches a miss too: a visit to /<slug> before this record existed must not keep the new slug dead
        slugs = [s for s in records.mapped("website_slug") if s]
        if slugs:
            try:
                self.env["zero_sudo.security.utils"]._notify_cache_invalidation(self._name, slugs)
            except Exception as e:  # audit-ignore-catch-all
                # Same reason as the write() and unlink() guards: the cache ping is best effort, and a
                # pg_notify() failure raises a psycopg2 error, which must not abort creating the record.
                _logger.warning("Failed to notify cache invalidation on create for %s: %s", slugs, e)
        return records

    # # Verified by [@ANCHOR: user_websites:test_slug_cache_invalidation]

    # # Verified by [@ANCHOR: user_websites:test_group_slug_cache_invalidation]
    # (real coverage: see edge_routing:COMM_mixin_write's own claim)
    # [@ANCHOR: edge_routing:COMM_mixin_write]
    def write(self, vals):
        if vals.get("website_slug"):
            slug_to_check = slugify(vals["website_slug"])
            if slug_to_check in reserved_slug_words(self.env):
                raise ValidationError(_("The slug '%s' is reserved and cannot be used.") % vals["website_slug"])
            
            if len(self) > 1:
                raise UserError(_("Cannot assign the same website slug to multiple records."))
            vals["website_slug"] = self._generate_unique_slug(
                vals["website_slug"], record_id=self.id
            )
        
        if (
            len(self) == 1
            and not vals.get("website_slug")
            and not self.website_slug
            and "name" in vals
            and not self.env.context.get("edge_routing_no_name_slug")
        ):
            vals["website_slug"] = self._generate_unique_slug(vals["name"], record_id=self.id)

        old_slugs = [s for s in self.mapped("website_slug") if s]
        
        res = super().write(vals)

        if "website_slug" in vals or "name" in vals:
            new_slugs = [s for s in self.mapped("website_slug") if s]
            all_slugs_to_invalidate = list(set(old_slugs + new_slugs))
            
            if all_slugs_to_invalidate:
                try:
                    self.env["zero_sudo.security.utils"]._notify_cache_invalidation(
                        self._name, all_slugs_to_invalidate
                    )
                except Exception as e:  # audit-ignore-catch-all
                    # _notify_cache_invalidation()
                    # issues a raw `self.env.cr.execute("SELECT
                    # pg_notify(...)")`; any DB/connection-level failure
                    # there raises a psycopg2 error, not KeyError/ValueError.
                    # A transient DB hiccup during this best-effort cache
                    # ping would otherwise propagate out of write(),
                    # aborting the whole record update.
                    _logger.warning("Failed to notify cache invalidation for %s: %s", all_slugs_to_invalidate, e)
                    
            # Handle the batch write edge case for missing slugs when name is updated
            if "name" in vals and len(self) > 1:
                records_to_update = self.filtered(lambda r: not r.website_slug and r.name)
                if records_to_update:
                    updates = []
                    assigned_slugs = set(all_slugs_to_invalidate)
                    for record in records_to_update:
                        new_slug = self._generate_unique_slug(
                            record.name, record_id=record.id, forbidden_slugs=assigned_slugs
                        )
                        assigned_slugs.add(new_slug)
                        updates.append((record.id, new_slug))
                        
                    if updates:
                        values_sql = psql.SQL(', ').join(psql.SQL('(%s, %s)') for _ in updates)
                        query = psql.SQL("UPDATE {} AS t SET website_slug = c.website_slug FROM (VALUES {}) AS c(id, website_slug) WHERE t.id = c.id").format(
                            psql.Identifier(self._table),
                            values_sql
                        )
                        params = []
                        for rid, slug in updates:
                            params.extend([rid, slug])
                        self.env.cr.execute(query, params)
                        records_to_update.invalidate_recordset(['website_slug'])
                        # the raw UPDATE above skipped create/write, so a miss cached for one of the new slugs must be cleared here
                        try:
                            self.env["zero_sudo.security.utils"]._notify_cache_invalidation(self._name, [slug for _rid, slug in updates if slug])
                        except Exception as e:  # audit-ignore-catch-all
                            # same best-effort cache ping as above: a DB/connection error must not abort the update
                            _logger.warning("Failed to notify cache invalidation for the batch slugs: %s", e)

        return res

    # [@ANCHOR: edge_routing:COMM_mixin_unlink]
    def unlink(self):
        slugs = [s for s in self.mapped("website_slug") if s]
        res = super().unlink()
        if slugs:
            try:
                self.env["zero_sudo.security.utils"]._notify_cache_invalidation(
                    self._name, slugs
                )
            except Exception as e:  # audit-ignore-catch-all
                # Same reason as the write() and domain.py cache-invalidation
                # guards -- pg_notify() raises a psycopg2 error, not
                # KeyError/ValueError, on a DB/connection failure.
                _logger.warning("Failed to notify local cache invalidation on unlink for %s: %s", slugs, e)
        return res
