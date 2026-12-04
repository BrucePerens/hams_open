# -*- coding: utf-8 -*-
# Copyright © HAMS project. AGPL-3.0-or-later.
import json
import logging
import re
from urllib.parse import urlparse
from odoo import models, api, fields, _
from odoo.exceptions import AccessError
from ..utils import cache_plan, zone_settings_plan
from ..utils.cloudflare_api import (
    get_zone_ruleset_checked,
    update_zone_ruleset,
    create_zone_ruleset,
    get_zone_setting_checked,
    get_bot_fight_mode_checked,
    update_zone_setting,
    update_bot_fight_mode,
)

_logger = logging.getLogger(__name__)

CACHE_PHASE = "http_request_cache_settings"

DEFAULT_WAF_RULES = [
    {
        "sequence": 10,
        "name": "Block Legacy XML-RPC",
        "action": "block",
        "expression": '(http.request.uri.path contains "/xmlrpc")',
        "description": "SECURITY: Blocks legacy XML-RPC access.",
    },
    {
        "sequence": 20,
        "name": "Protect Database Manager",
        "action": "block",
        "expression": '(http.request.uri.path contains "/web/database/") or (http.request.uri.path eq "/odoo/database/manager") or (http.request.uri.path eq "/odoo/database/selector")',
        "description": "SECURITY: Prevents public access to the Odoo database manager interface. "
        "The real routes on this Odoo version (odoo/addons/web/controllers/database.py) are all "
        "under /web/database/ -- manager, selector, create, duplicate, drop, backup, restore, "
        "change_password, list -- not /odoo/database/*, which doesn't exist as a route in this "
        "version and was blocking nothing. Found via the 2026-08-26 usability-audit run reaching "
        "the live /web/database/manager screen unauthenticated (USABILITY_AUDIT_SIMULATED_HAM.md's "
        "2026-08-27 triage). Keeping the /odoo/database/* entries too in case a future Odoo "
        "upgrade reintroduces routes there.",
    },
]


# [@ANCHOR: cloudflare_config_manager_cloudflare_config_manager]
class CloudflareConfigManager(models.AbstractModel):
    _name = "cloudflare.config.manager"
    _description = "Cloudflare Configuration Manager"
    name = fields.Char(string="Name", default=lambda self: self._description)

    @api.model
    # [@ANCHOR: cloudflare:COMM_trigger_edge_purge_static_assets]
    def _trigger_edge_purge_static_assets(self):
        """
        Scans static directories during Odoo boot. If a modification is detected,
        it automatically triggers an edge purge for the 'odoo-static-assets' Cache-Tag.
        """
        max_mtime = 0.0
        utils = self.env["zero_sudo.security.utils"]

        # ADR-0064: The Cloudflare Purge account lacks base.group_user and cannot read ir.module.module.
        # We must use the generalized facility service account for deep framework reads.
        try:
            facility_uid = utils._get_service_uid(
                "zero_sudo.odoo_facility_service_internal"
            )
        except AccessError as e:
            _logger.info(
                "Service accounts not yet available, deferring static mtime check: %s",
                e,
            )
            return

        # ADR-0002: Use mixin to perform memory-based scan
        max_mtime, _ = self.env["caching.mixin"].with_user(facility_uid).get_fs_stats()
        latest_mtime = int(max_mtime)

        try:
            # Use centralized config utilities instead of manual service environments
            # Read uncached: _get_system_param is cached for the life of the worker and the write below never clears it, so a cron
            # worker kept reading its first "0" and purged every ten minutes. The key is whitelisted (checked by the cached reader too).
            last_mtime = int(
                utils._read_system_param("cloudflare.last_static_mtime", "0")
            )

            # Any change counts, not only a newer one: a rollback puts older files back (their old mtimes) and a deleted file lowers the
            # newest mtime, and the edge copy of either is stale.
            if latest_mtime != last_mtime:
                # Trigger the purge using the specific purger environment
                env_purger = utils._get_service_env("cloudflare.user_cloudflare_purge")

                # Multi-Website Purge: Static assets should be purged across all configured websites
                # We use the purger environment to access website credentials securely
                last_id = 0
                create_vals = []
                while True:
                    websites = env_purger["website"].search(
                        [("id", ">", last_id)], order="id asc", limit=1000
                    )
                    if not websites:
                        break
                    last_id = websites[-1].id
                    for website in websites:
                        token, zone_id = website._get_cloudflare_credentials()
                        if token and zone_id:
                            create_vals.append({
                                "target_item": "odoo-static-assets",
                                "purge_type": "tag",
                                "website_id": website.id
                            })
                            # Verified by [@ANCHOR: cloudflare:test_static_host_purge_rows]
                            # A module's /static/ files keep their URL when they change, and the website's CDN host
                            # (static.hams.com) is cached by Cloudflare: purge that host whole.
                            cdn_host = website.cdn_activated and urlparse(website.cdn_url or "").hostname
                            if cdn_host:
                                create_vals.append({"target_item": cdn_host, "purge_type": "host", "website_id": website.id})
                if create_vals:
                    env_purger["cloudflare.purge.queue"].create(create_vals)
                # Recorded only after the purge rows exist: if queuing them fails, the next run sees the change again and tries again,
                # instead of the change being marked as handled with no purge ever queued.
                utils._set_system_param(
                    "cloudflare.last_static_mtime", str(latest_mtime)
                )

                _logger.info(
                    "[*] Static assets changed (%s != %s). Triggered Cloudflare purge for 'odoo-static-assets' across all websites.",
                    latest_mtime,
                    last_mtime,
                )
        except (ValueError, OSError, RuntimeError, AccessError) as e:
            _logger.exception("Failed to process static mtime purge: %s", e)

    @api.private
    @api.model
    # [@ANCHOR: cloudflare:COMM_initialize_cloudflare_state]
    def initialize_cloudflare_state(self):
        # This is a public (non-underscore-prefixed) @api.model method on an
        # AbstractModel with no ir.model.access.csv row of its own -- exactly
        # the same RPC-exposure shape _check_waf_caller_authorized's own
        # comment documents for action_pull_waf_rules/action_push_waf_rules,
        # and the same gate is applied to cloudflare.waf.ban_ip. Without it,
        # any authenticated caller (including the public
        # website user, since `website` grants base.group_public read)
        # could invoke this directly, and it reads
        # website._get_cloudflare_credentials() for every website with NO
        # with_user() elevation of its own -- so on a warm
        # @distributed_cache() hit (realistically the common case, since
        # post_init_hook/cron paths call it regularly) the real, decrypted
        # per-website Cloudflare API token comes back without the field's
        # own group-restricted ACL check ever running, and gets used to
        # make real outbound Cloudflare API calls and to overwrite local
        # cloudflare.waf.rule / cloudflare.config.backup records. Gating
        # here, before any of that, closes it the same way as for the sibling
        # actions.
        self._check_waf_caller_authorized()
        _logger.info("[*] Initializing Cloudflare Edge State across Websites...")
        websites_to_pull = []
        websites_to_push = []
        last_id = 0
        while True:
            websites = self.env["website"].search(
                [("id", ">", last_id)], order="id asc", limit=1000
            )
            if not websites:
                break
            last_id = websites[-1].id
            for website in websites:
                token, zone_id = website._get_cloudflare_credentials()
                if not token or not zone_id:
                    continue
                if website._cloudflare_shared_zone_refusal():
                    _logger.info("[=] %s shares its Cloudflare zone; the edge state is not initialised from it.", website.name)
                    continue

                # A Cloudflare outage or a token that cannot read the zone must not look like "no ruleset":
                # the default rules would then be pushed over the real ones.
                state, existing_ruleset = get_zone_ruleset_checked(
                    "http_request_firewall_custom", token, zone_id
                )
                if state == "error":
                    _logger.warning(
                        "[!] Cloudflare ruleset for %s could not be read (%s); leaving it alone.",
                        website.name, existing_ruleset,
                    )
                    continue
                if existing_ruleset and existing_ruleset.get("rules"):
                    _logger.info(
                        "[+] Existing rules detected for %s. Backing up and syncing.",
                        website.name,
                    )
                    # ADR-0001: Headless Mutation Context
                    self.env["cloudflare.config.backup"].create(
                        {
                            "name": f"Pre-Odoo Backup ({website.name})",
                            "raw_json": json.dumps(existing_ruleset, indent=4),
                            "website_id": website.id,
                        }
                    )
                    websites_to_pull.append((website, existing_ruleset))
                else:
                    websites_to_push.append(website)

        if websites_to_pull:
            pull_website_ids = [w.id for w, _ in websites_to_pull]
            self.env["cloudflare.waf.rule"].search(
                [("website_id", "in", pull_website_ids)], limit=10000
            ).unlink()
            
            pull_vals = []
            for website, existing_ruleset in websites_to_pull:
                pull_vals += self._waf_rule_vals_from_cloudflare(website, existing_ruleset.get("rules", []))
            if pull_vals:
                self.env["cloudflare.waf.rule"].create(pull_vals)
                
        if websites_to_push:
            push_vals = []
            for website in websites_to_push:
                for rule_vals in DEFAULT_WAF_RULES:
                    vals = dict(rule_vals)
                    vals["website_id"] = website.id
                    push_vals.append(vals)

            if push_vals:
                self.env["cloudflare.waf.rule"].create(push_vals)

            for website in websites_to_push:
                self.action_push_waf_rules(website_id=website.id)

    # [@ANCHOR: cloudflare:COMM_waf_rule_vals_from_cloudflare]
    def _waf_rule_vals_from_cloudflare(self, website, rules):
        """Create-values for the Odoo rows of one website's Cloudflare custom-firewall rules.

        A rule's name is the text before the first colon of its description (so the default rules'
        "SECURITY: ..." descriptions both read "SECURITY"), but names are unique per website and never
        empty: a repeated or missing name gets " (2)", " (3)" or the rule id, so one such rule cannot
        make the whole pull fail on the constraint.
        """
        vals_list = []
        used = set()
        for i, r in enumerate(rules):
            name = (r.get("description") or "").split(":")[0][:50].strip() or f"Imported Rule {r.get('id') or i + 1}"
            unique, n = name, 2
            while unique in used:
                unique = f"{name} ({n})"
                n += 1
            used.add(unique)
            vals_list.append(
                {
                    "sequence": (i + 1) * 10,
                    "name": unique,
                    "action": r.get("action", "block"),
                    "expression": r.get("expression", ""),
                    "description": r.get("description") or "",
                    "active": r.get("enabled", True),
                    "website_id": website.id,
                }
            )
        return vals_list

    # [@ANCHOR: cloudflare:COMM_check_waf_caller_authorized]
    def _check_waf_caller_authorized(self):
        # Adversarial security review, 2026-09-03: action_pull_waf_rules
        # and action_push_waf_rules are public (non-underscore-prefixed)
        # @api.model methods, directly reachable via /web/dataset/call_kw
        # by any authenticated session. Both call
        # website._get_cloudflare_credentials() unconditionally, with no
        # caller-permission check at all -- and that method is wrapped in
        # @distributed_cache(), whose own cache key never includes
        # self.env.user, so a cache hit (realistically almost always warm,
        # since post_init_hook/purge_queue/tunnel-sync all call it
        # regularly as elevated/cron users) returns the site's real,
        # decrypted Cloudflare API token WITHOUT the field-level ACL check
        # inside that method ever running -- an unprivileged caller gets
        # the real production secret used against the real Cloudflare API
        # before any local ACL has a chance to block anything. Checking
        # here, in the actual RPC entry point, runs on every call
        # regardless of cache state (unlike a check placed inside the
        # cached method itself, which a cache hit would skip entirely).
        if not (
            self.env.user.has_group("cloudflare.group_cloudflare_waf")
            or self.env.user.has_group("base.group_system")
            or self.env.user.is_service_account
        ):
            raise AccessError(_("You are not authorized to manage the Cloudflare WAF."))

    @api.private
    @api.model
    def action_pull_waf_rules(self, website_id=None):
        # [@ANCHOR: cf_action_pull_waf_rules]
        self._check_waf_caller_authorized()
        website = (
            self.env["website"].browse(website_id)
            if website_id
            else self.env["website"].get_current_website()
        )
        token, zone_id = website._get_cloudflare_credentials()
        refusal = website._cloudflare_shared_zone_refusal()
        if refusal:
            # The zone's ruleset holds the other domains' rules too: they must not become this website's own.
            return False, refusal

        state, existing_ruleset = get_zone_ruleset_checked(
            "http_request_firewall_custom", token, zone_id
        )
        if state == "error":
            return False, f"REFUSED: the Cloudflare ruleset for {website.name} could not be read ({existing_ruleset}); nothing was changed."
        if not existing_ruleset:
            return (
                False,
                f"No custom firewall ruleset found in Cloudflare for {website.name}.",
            )

        # ADR-0001: Headless Mutation Context
        self.env["cloudflare.waf.rule"].search(
            [("website_id", "=", website.id)], limit=1000
        ).unlink()

        vals_list = self._waf_rule_vals_from_cloudflare(website, existing_ruleset.get("rules", []))
        if vals_list:
            # ADR-0001: Headless Mutation Context
            self.env["cloudflare.waf.rule"].create(vals_list)
        return True, f"Successfully pulled rules from Cloudflare for {website.name}."

    @api.private
    @api.model
    def action_push_waf_rules(self, website_id=None):
        # [@ANCHOR: cf_action_push_waf_rules]
        self._check_waf_caller_authorized()
        website = (
            self.env["website"].browse(website_id)
            if website_id
            else self.env["website"].get_current_website()
        )
        token, zone_id = website._get_cloudflare_credentials()
        if not token or not zone_id:
            return False, f"Missing API credentials for {website.name}."
        # A website in a shared zone (cloudflare_purge_hosts) may push only host-scoped rules, and only into a zone
        # whose custom firewall ruleset is absent or is this website's own: it never replaces another domain's rules.
        hosts = website._cloudflare_purge_hosts()
        ruleset_name = f"Odoo WAF Rules - {website.name}"
        if hosts and not all(re.fullmatch(r"[a-z0-9.-]+", h) for h in hosts):
            return False, "REFUSED: cloudflare_purge_hosts holds a name that is not a plain host name; nothing was pushed."

        state, existing_ruleset = get_zone_ruleset_checked(
            "http_request_firewall_custom", token, zone_id
        )
        if state == "error":
            return False, f"REFUSED: the Cloudflare ruleset for {website.name} could not be read ({existing_ruleset}); nothing was pushed."
        if hosts and state == "ok" and (existing_ruleset or {}).get("name") != ruleset_name:
            return False, website._cloudflare_shared_zone_refusal()

        odoo_rules = self.env["cloudflare.waf.rule"].search(
            [("website_id", "=", website.id)], limit=1000
        )
        if not odoo_rules and state == "absent":
            # The default rules are seeded only by the install hook, which skips a website that has no credentials
            # yet; without this the zone could stay without any WAF rule (live: /xmlrpc and /web/database/ open).
            odoo_rules = self.env["cloudflare.waf.rule"].create(
                [dict(vals, website_id=website.id) for vals in DEFAULT_WAF_RULES]
            )

        host_scope = "http.host in {%s}" % " ".join(f'"{h}"' for h in hosts)
        cf_rules_payload = []
        for r in odoo_rules:
            cf_rules_payload.append(
                {
                    "action": r.action,
                    "expression": f"({host_scope}) and ({r.expression})" if hosts else r.expression,
                    "description": r.description or r.name,
                    "enabled": r.active,
                }
            )

        ruleset_payload = {
            "name": ruleset_name,
            "kind": "zone",
            "phase": "http_request_firewall_custom",
            "rules": cf_rules_payload,
        }

        if existing_ruleset and "id" in existing_ruleset:
            return update_zone_ruleset(
                existing_ruleset["id"], ruleset_payload, token, zone_id
            )
        else:
            return create_zone_ruleset(ruleset_payload, token, zone_id)

    # [@ANCHOR: cloudflare:COMM_cache_build_ruleset_rules]
    @api.model
    def _build_cache_ruleset_rules(self, website):
        """Turn the website's active cache rules into Cloudflare cache-settings rules.

        Bypass rules go first whatever their sequence, so no moment exists where a
        cache rule is live without the bypass in front of it (decision 112).
        """
        rules = self.env["cloudflare.cache.rule"].search(
            [
                ("active", "=", True),
                "|",
                ("website_id", "=", website.id),
                ("website_id", "=", False),
            ],
            limit=1000,
        )
        ordered = rules.sorted(lambda r: (r.action != "bypass", r.sequence, r.id))
        # Cloudflare applies EVERY matching cache-settings rule, a later one overriding an earlier one's
        # settings, so a bypass rule in front does not stop a cache rule behind it from caching the same
        # request. Each cache rule therefore carries the negation of every bypass condition itself.
        bypass_exprs = [(r.expression or "true").strip() for r in ordered if r.action == "bypass"]
        payload = []
        for r in ordered:
            expression = (r.expression or "true").strip()
            if r.action != "bypass":
                for b in bypass_exprs:
                    expression = f"({expression}) and not ({b})" if expression != "true" else f"not ({b})"
            if r.action == "bypass":
                params = {"cache": False}
            elif r.edge_cache_ttl and r.edge_cache_ttl > 0:
                params = {
                    "cache": True,
                    "edge_ttl": {"mode": "override_origin", "default": r.edge_cache_ttl},
                    "browser_ttl": {"mode": "respect_origin"},
                }
            else:
                params = {"cache": True, "edge_ttl": {"mode": "respect_origin"}, "browser_ttl": {"mode": "respect_origin"}}
            payload.append(
                {
                    "action": "set_cache_settings",
                    "action_parameters": params,
                    "expression": expression,
                    "description": r.name,
                    "enabled": True,
                }
            )
        return payload

    # [@ANCHOR: cloudflare:COMM_cache_plan_cache_rules]
    @api.private
    @api.model
    def plan_cache_rules(self, website_id=None):
        """What pushing the Odoo cache rules would do. Reads Cloudflare (GET only), writes nothing.

        Returns {"ok", "message", "text", "hash", "writes", "rules", "ruleset_id", "ruleset_name"}. `ok` is
        False when the plan is refused (no credentials, Cloudflare unreadable, an unmanaged rule would
        change); nothing is then to be applied.
        """
        self._check_waf_caller_authorized()
        website = (
            self.env["website"].browse(website_id)
            if website_id
            else self.env["website"].get_current_website()
        )
        token, zone_id = website._get_cloudflare_credentials()
        if not token or not zone_id:
            return {"ok": False, "message": f"Missing API credentials for {website.name}.", "text": "", "writes": 0}
        refusal = website._cloudflare_shared_zone_refusal()
        if refusal:
            return {"ok": False, "message": refusal, "text": "", "writes": 0}
        state, ruleset = get_zone_ruleset_checked(CACHE_PHASE, token, zone_id)
        if state == "error":
            return {"ok": False, "message": f"REFUSED: Cloudflare's cache-settings ruleset could not be read ({ruleset}); "
                                            "nothing is planned.", "text": "", "writes": 0}
        remote = (ruleset or {}).get("rules") or []
        names = self.env["cloudflare.cache.rule"].with_context(active_test=False).search([], limit=10000).mapped("name")
        plan = cache_plan.merge(remote, self._build_cache_ruleset_rules(website), names)
        text = cache_plan.render(plan, "does not exist yet" if state == "absent" else f"{len(remote)} rule(s) now")
        writes = sum(1 for e in plan["entries"] if e["action"] in (cache_plan.CREATE, cache_plan.UPDATE, cache_plan.DELETE))
        ok = not plan["problems"]
        if not ok:
            text = "REFUSED: " + "; ".join(plan["problems"]) + "\n\n" + text
        return {"ok": ok, "message": text if not ok else "Planned.", "text": text, "hash": plan["hash"], "writes": writes,
                "rules": plan["rules"], "ruleset_id": (ruleset or {}).get("id"), "ruleset_name": (ruleset or {}).get("name"),
            }

    # [@ANCHOR: cloudflare:COMM_cache_action_push_cache_rules]
    @api.private
    @api.model
    def action_push_cache_rules(self, website_id=None, plan_hash=None):
        """Push the Odoo cache rules to Cloudflare's http_request_cache_settings phase.

        Plans first and refuses if the plan is refused. Rules Odoo does not manage are carried through
        untouched. With `plan_hash`, applies only if the plan is still exactly the reviewed one.
        """
        plan = self.plan_cache_rules(website_id=website_id)
        if not plan["ok"]:
            return False, plan["message"]
        if plan_hash and plan_hash != plan["hash"]:
            return False, "REFUSED: Cloudflare or the Odoo rows changed since the plan was shown; plan again."
        if not plan["writes"]:
            return True, "Nothing to do: Cloudflare already holds these cache rules."
        website = (
            self.env["website"].browse(website_id)
            if website_id
            else self.env["website"].get_current_website()
        )
        token, zone_id = website._get_cloudflare_credentials()
        payload = {
            "name": plan["ruleset_name"] or f"Odoo Cache Rules - {website.name}",
            "kind": "zone",
            "phase": CACHE_PHASE,
            "rules": plan["rules"],
        }
        if plan["ruleset_id"]:
            ok, msg = update_zone_ruleset(plan["ruleset_id"], payload, token, zone_id)
        else:
            ok, msg = create_zone_ruleset(payload, token, zone_id)
        if ok:
            # Read it back: the unmanaged rules must be exactly what they were.
            state, after = get_zone_ruleset_checked(CACHE_PHASE, token, zone_id)
            names = self.env["cloudflare.cache.rule"].with_context(active_test=False).search([], limit=10000).mapped("name")
            kept = [cache_plan.clean(r) for r in ((after or {}).get("rules") or []) if r.get("description") not in names]
            before = [r for r in plan["rules"] if r.get("description") not in names]
            if state != "ok" or [r.get("id") for r in kept] != [r.get("id") for r in before]:
                return False, "Pushed, but the read-back does not match the plan; check the zone's cache rules."
        return ok, msg

    # [@ANCHOR: cloudflare:COMM_zone_settings_plan]
    @api.private
    @api.model
    def plan_zone_settings(self, website_id=None):
        """What pushing the website's `cloudflare.zone.settings` row would change. Reads Cloudflare (GET only).

        Returns {"ok", "message", "text", "hash", "writes", "changes"}. `ok` is False (nothing to apply) when
        credentials are missing, the website has more than one row, or any setting could not be read: an
        unreadable setting is never taken for unset.
        """
        self._check_waf_caller_authorized()
        website = (
            self.env["website"].browse(website_id)
            if website_id
            else self.env["website"].get_current_website()
        )
        token, zone_id = website._get_cloudflare_credentials()
        if not token or not zone_id:
            return {"ok": False, "message": f"Missing API credentials for {website.name}.", "text": "", "writes": 0}
        refusal = website._cloudflare_shared_zone_refusal()
        if refusal:
            return {"ok": False, "message": refusal, "text": "", "writes": 0}
        rows = self.env["cloudflare.zone.settings"].search(
            ["|", ("website_id", "=", website.id), ("website_id", "=", False)], limit=10
        )
        if len(rows) != 1:
            return {"ok": False, "writes": 0, "text": "",
                    "message": f"REFUSED: {website.name} has {len(rows)} zone-settings rows; exactly one is needed."}
        desired = zone_settings_plan.desired_from_row(rows.ssl_mode, rows.auto_minify, rows.bot_fight_mode)
        remote = {}
        for key in desired:
            if key == "bot_fight_mode":
                state, value = get_bot_fight_mode_checked(token, zone_id)
            else:
                state, value = get_zone_setting_checked(key, token, zone_id)
            if state != "ok":
                return {"ok": False, "writes": 0, "text": "",
                        "message": f"REFUSED: Cloudflare's {key} setting could not be read ({value}); nothing is planned."}
            remote[key] = value
        plan = zone_settings_plan.make(remote, desired)
        return {"ok": True, "message": "Planned.", "text": zone_settings_plan.render(plan), "hash": plan["hash"],
                "writes": len(plan["changes"]), "changes": plan["changes"]}

    # [@ANCHOR: cloudflare:COMM_zone_settings_push]
    @api.private
    @api.model
    def action_push_zone_settings(self, website_id=None, plan_hash=None):
        """Apply the zone-settings plan: write only the settings that differ, report each one.

        With `plan_hash`, applies only if the plan is still exactly the reviewed one. Returns (ok, text).
        """
        plan = self.plan_zone_settings(website_id=website_id)
        if not plan["ok"]:
            return False, plan["message"]
        if plan_hash and plan_hash != plan["hash"]:
            return False, "REFUSED: Cloudflare or the Odoo row changed since the plan was shown; plan again."
        if not plan["writes"]:
            return True, "Nothing to do: Cloudflare already holds these zone settings."
        website = (
            self.env["website"].browse(website_id)
            if website_id
            else self.env["website"].get_current_website()
        )
        token, zone_id = website._get_cloudflare_credentials()
        lines, all_ok = [], True
        for key, value in plan["changes"].items():
            if key == "bot_fight_mode":
                ok, msg = update_bot_fight_mode(value, token, zone_id)
            else:
                ok, msg = update_zone_setting(key, value, token, zone_id)
            all_ok = all_ok and ok
            lines.append(f"{'OK' if ok else 'FAILED'} {key}: {msg}")
        again = self.plan_zone_settings(website_id=website_id)
        if all_ok and (not again["ok"] or again["writes"]):
            all_ok = False
            lines.append("Written, but the read-back does not match the plan; check the zone settings.")
        return all_ok, "\n".join(lines)
