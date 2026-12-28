# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# License: AGPL-3.0

from odoo import models, fields, api, exceptions, _
from odoo.tools import config
from odoo.addons.edge_routing.utils import reserved_slug_words
import logging
import re
import requests

_logger = logging.getLogger(__name__)

# A real DNS name: two or more dot-separated labels of letters, digits and inner hyphens. This list is
# comma-joined into the certbot check target and sent to Cloudflare, so a comma, slash or space must never get in.
# Matched with fullmatch(): a `$` also matches before a trailing newline, which would let "example.com\n" in.
_FQDN_RE = re.compile(r"(?=.{1,253}\Z)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?")


# [@ANCHOR: edge_routing_domain_edge_routing_domain]
class EdgeRoutingDomain(models.Model):
    _name = "edge.routing.domain"
    _description = "Custom Domain Mapping"

    name = fields.Char("Custom Domain", required=True, copy=False, help="e.g. www.myclub.org")
    target_slug = fields.Char(
        "Target Slug", required=True, help="The website_slug this domain maps to"
    )

    target_missing = fields.Boolean(
        "Target Slug Missing", compute="_compute_target_missing",
        help="True when no site holds the target slug any more (the slug was freed after the domain was saved).",
    )

    _name_uniq = models.Constraint("UNIQUE(name)", "This domain is already mapped!")

    # [@ANCHOR: edge_routing:COMM_domain_slugs_in_use]
    @api.model
    def _slugs_in_use(self, slugs):
        """Which of `slugs` some routing model (member, group, ...) holds now. Read as the edge-routing service
        account, as the mixin does, because the writer of a domain is not a reader of every site model."""
        slugs = {s.lower() for s in slugs if s}
        if not slugs:
            return set()
        env_svc = self.env
        if self.env.registry.loaded:
            self.env.cr.execute(
                "SELECT 1 FROM ir_model_data WHERE module=%s AND name=%s",
                ("edge_routing", "edge_routing_service_account"),
            )
            if self.env.cr.fetchone():
                env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
                    "edge_routing.edge_routing_service_account"
                )
        found = set()
        for model_name in self.env["edge.routing.mixin"]._get_routing_models():
            rows = env_svc[model_name].with_context(active_test=False).search_read(
                [("website_slug", "in", list(slugs))], ["website_slug"]
            )
            found.update(r["website_slug"] for r in rows)
        return found

    # [@ANCHOR: edge_routing:COMM_domain_compute_target_missing]
    @api.depends("target_slug")
    def _compute_target_missing(self):
        # Not stored: a slug can be freed (member renamed, site deleted) long after the domain was saved.
        in_use = self._slugs_in_use(self.mapped("target_slug"))
        for record in self:
            record.target_missing = bool(record.target_slug) and record.target_slug.lower() not in in_use

    # [@ANCHOR: edge_routing:COMM_domain_check_name]
    @api.constrains("name", "target_slug")
    def _check_name(self):
        # The live list (fixed words, first segment of every registered route, language prefixes), as for
        # member and group site slugs: a custom domain must not map onto a built-in page either.
        reserved = reserved_slug_words(self.env)
        for record in self:
            if not record.name or not _FQDN_RE.fullmatch(record.name.lower()):
                raise exceptions.ValidationError(
                    _("Domain must be a valid FQDN (e.g. www.myclub.org)")
                )
            if record.target_slug and record.target_slug.lower() in reserved:
                raise exceptions.ValidationError(
                    _("This target slug is reserved and cannot be used.")
                )
        in_use = self._slugs_in_use(self.mapped("target_slug"))
        for record in self:
            if record.target_slug and record.target_slug.lower() not in in_use:
                raise exceptions.ValidationError(
                    _("No site uses the target slug '%s'.") % record.target_slug
                )

    # [@ANCHOR: edge_routing:COMM_domain_push_pagerduty]
    @api.private
    @api.model
    def push_all_to_pager_duty(self):
        """
        Pushes the full domain routing table to PagerDuty.
        Designed to be executed asynchronously via ir.cron.
        """
        # Resolve service user securely
        if self.env.registry.loaded:
            self.env.cr.execute("SELECT 1 FROM ir_model_data WHERE module=%s AND name=%s", ('edge_routing', 'edge_routing_service_account'))  # Tested by [@ANCHOR: test_edge_routing_service_account_sql_check]
            if self.env.cr.fetchone():
                svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                    "edge_routing.edge_routing_service_account"
                )
                env_svc = self.with_user(svc_uid).env
            else:
                env_svc = self.env
        else:
            env_svc = self.env

        all_domains = []
        last_id = 0
        while True:
            batch = env_svc["edge.routing.domain"].search([("id", ">", last_id)], limit=1000, order="id ASC")
            if not batch:
                break
            all_domains.extend(batch.mapped("name"))
            last_id = batch[-1].id

        if "ham.dns.zone" in env_svc:
            try:
                # The savepoint is load-bearing, not
                # decorative. _get_service_env()'s
                # own SQL-backed uid lookup can raise a real Postgres
                # `RAISE EXCEPTION`, which aborts the transaction; the
                # outer `except Exception` here already recovers this
                # specific function's own control flow either way (no
                # further DB call follows in this function today), but
                # without the savepoint the transaction stays poisoned
                # for whatever runs next in the SAME transaction --
                # e.g. ir.cron's own end-of-job bookkeeping writes, if
                # this method is invoked as part of a larger cron
                # transaction rather than getting its own.
                with self.env.cr.savepoint():
                    dns_env_svc = env_svc["zero_sudo.security.utils"]._get_service_env("ham_dns.user_dns_api_service")
                    last_id = 0
                    while True:
                        dns_batch = dns_env_svc["ham.dns.zone"].search(
                            # Personal member zones (<callsign>.hams.com) are DNS-only, never served from hams1, so
                            # the certbot check must not require them to resolve there.
                            [("id", ">", last_id), ("is_personal_alias_zone", "=", False)], limit=1000, order="id ASC"
                        )
                        if not dns_batch:
                            break
                        all_domains.extend(dns_batch.mapped("name"))
                        last_id = dns_batch[-1].id
            except Exception as e:  # audit-ignore-catch-all
                # Catch broadly, not just (KeyError, ValueError):
                # _get_service_env() -> _get_service_uid() raises
                # AccessError on a bad/missing xml_id, and the underlying
                # SQL-backed uid resolution can raise a psycopg2 error,
                # neither of which is a KeyError/ValueError. A real
                # DNS-zone lookup failure of either kind is turned into one
                # UserError that names the cause.
                # The push REPLACES the certbot check's target, so a list without the DNS zones would
                # silently drop them from certificate monitoring: push nothing and fail the cron run; the next run retries.
                raise exceptions.UserError(
                    "PagerDuty domain sync failed: the ham.dns.zone lookup failed: %s" % (e,)
                ) from e

        unique_domains = list(set(all_domains))

        # A slug freed after its domain was saved leaves the domain pointing at nothing; say so on every push.
        dangling = env_svc["edge.routing.domain"].search([]).filtered("target_missing").mapped("name")
        if dangling:
            _logger.warning("Custom domains whose target slug no site holds any more: %s", ", ".join(sorted(dangling)))

        # This POST must carry an `api_identity`: without it EVERY sync is
        # refused by pager_duty's shared-secret gate. The receiving route
        # (pager_duty/controllers/domain_api.py,
        # the pager_duty:update_domains anchor) is `auth="public"` and
        # gated solely on `hmac.compare_digest(api_identity,
        # <pager_duty.domain_api_identity>)`; with the field absent it
        # returns {"status": "error", "message": "Unauthorized"} -- and
        # because that is a `type="jsonrpc"` route, the refusal arrives
        # inside an HTTP *200* envelope, so `raise_for_status()` below sees
        # nothing wrong. The domain
        # list would then silently never reach `pager.check.
        # update_lets_encrypt_domains()`, on every scheduled run and
        # every domain create/write/unlink trigger.
        api_identity = env_svc["zero_sudo.security.utils"]._get_system_param(
            "pager_duty.domain_api_identity"
        )
        if not api_identity:
            # Raise (the cron's failure is reported by hams_helpdesk) rather than POSTing a request the endpoint is
            # guaranteed to refuse: each refusal also increments that
            # route's own per-source-IP failed-attempt counter, so a
            # silent retry loop locks this origin out of it entirely.
            raise exceptions.UserError(
                "PagerDuty domain sync failed: system parameter "
                "'pager_duty.domain_api_identity' is not configured, so "
                "/api/v1/pager_duty/update_domains would refuse the push."
            )
        # Send to the API
        host = config.get('odoo_host') or 'odoo'
        response = requests.post(
            f"http://{host}:8069/api/v1/pager_duty/update_domains",
            json={
                "jsonrpc": "2.0",
                "method": "call",
                "params": {
                    "domains": unique_domains,
                    "api_identity": api_identity,
                },
            },
            timeout=5,
        )
        response.raise_for_status()
        # A JSON-RPC route answers an application-level refusal
        # ("Unauthorized", "Too many attempts", "Empty payload") with HTTP
        # 200 and the refusal in the body, so raise_for_status() above is
        # not a success check on its own. Raise so the refusal fails the cron run
        # instead of being indistinguishable from a successful sync.
        body = response.json()
        if body.get("error"):
            raise ValueError(
                "PagerDuty domain sync RPC error: %s" % (body["error"],)
            )
        result = body.get("result") or {}
        if result.get("status") != "success":
            # Only the endpoint's own status/message are echoed here --
            # never `api_identity`.
            raise ValueError(
                "PagerDuty domain sync refused (status=%s): %s"
                % (result.get("status"), result.get("message"))
            )

    # [@ANCHOR: edge_routing:COMM_domain_crud_cycle]
    def _trigger_pager_duty_sync(self):
        # This does not notify a distributed-cache invalidation for
        # get_target_slug_by_domain() (a @distributed_cache()-decorated lookup that no longer
        # exists; a repo-wide grep showed its only callers were its own tests, real custom-domain
        # traffic is routed by Odoo core's website.domain, and push_all_to_pager_duty() below, the
        # real consumer of this table, doesn't call it either). Only the PagerDuty sync trigger
        # is needed; there is no `names` parameter because it served solely the
        # cache-invalidation call.
        try:
            # Trigger cron to run asynchronously, avoiding thread exhaustion and batching O(N) fetches
            cron = self.env.ref('edge_routing.ir_cron_push_pager_duty', raise_if_not_found=False)
            if cron:
                # A failed INSERT aborts the whole transaction: the savepoint keeps the caller's create/write/unlink usable.
                with self.env.cr.savepoint():
                    cron._trigger()
        except Exception as e:  # audit-ignore-catch-all
            # cron._trigger() is a DB write (ir.cron.trigger)
            # that can fail for reasons beyond KeyError/ValueError; this path
            # is explicitly "best effort, don't block the CRUD op."
            _logger.warning("Failed to trigger PagerDuty sync cron: %s", e)

    # [@ANCHOR: edge_routing:COMM_domain_create]
    @api.model_create_multi
    def create(self, vals_list):
        for vals in vals_list:
            if vals.get("name"):
                vals["name"] = vals["name"].lower().strip()

        records = super(EdgeRoutingDomain, self).create(vals_list)
        self._trigger_pager_duty_sync()
        return records

    # [@ANCHOR: edge_routing:COMM_domain_write]
    def write(self, vals):
        if "name" in vals and vals["name"]:
            vals["name"] = vals["name"].lower().strip()

        res = super(EdgeRoutingDomain, self).write(vals)

        self._trigger_pager_duty_sync()
        return res

    # [@ANCHOR: edge_routing:COMM_domain_unlink]
    def unlink(self):
        res = super(EdgeRoutingDomain, self).unlink()
        self._trigger_pager_duty_sync()
        return res
