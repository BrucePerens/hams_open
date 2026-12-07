# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later

import hashlib
import inspect
import os
import shutil
import logging

import psycopg2.errors

from odoo.addons.distributed_redis_cache.redis_cache import (
    distributed_cache,
    invalidate_model_cache,
    notify_model_invalidation,
)
from odoo import models, api, fields, tools, _
from odoo.exceptions import AccessError, UserError
from odoo.http import request
from odoo.modules.module import get_manifest as odoo_get_manifest

from ..peer_address import is_loopback_peer
from .module_secrets import crypto_key_from_store
from odoo.addons.distributed_redis_cache import redis_cache as redis_cache_module

_logger = logging.getLogger(__name__)

# The Redis cache module cannot import this addon (this one depends on it), so it is handed the group `crypto` reader.
redis_cache_module.crypto_key_provider = crypto_key_from_store

# Module-level, process-lifetime cache of {(dbname, xml_id): uid} for every KNOWN service
# account, as of this worker's own startup -- see _preload_service_uid_cache()'s own docstring
# below for why this lives here (not on the model instance, not in an ORM cache) and exactly what
# it does and does not cache. A plain dict, not an LRU/ormcache: entries are never evicted, only
# ever added (at startup, and rarely again on a genuine post-startup cache-miss -- see
# _get_service_uid()).
#
# Keyed by (dbname, xml_id), not bare xml_id: this deployment is
# single-database today (db_name set in /etc/odoo/odoo.conf), so a bare xml_id key would happen
# to be safe right now -- but this dict is
# process-wide and module-level, shared by every registry any worker in this process ever builds.
# If this ever became a multi-database deployment (odoo-bin -d db1,db2, or a dbfilter routing
# multiple real databases through the same worker pool), two different databases' own service
# accounts sharing the same xml_id (a very likely collision -- xml_ids like
# "zero_sudo.config_service_internal" are the SAME string in every database that installs this
# module) would silently clobber each other's cached uid, handing one database's request the
# WRONG numeric uid for another database's own service account -- a cross-tenant privilege
# mix-up, not merely a wrong-answer bug. `ham_base/models/ir_config_parameter.py` already keys
# its own, structurally identical service-uid cache by db_name for exactly this reason (see its
# own `_SERVICE_UID_CACHE[db_name] = ...`); this follows that in-repo
# pattern. No behavior change for the current single-db
# deployment: `self.env.cr.dbname` is the same constant on every call in that shape.
_SERVICE_UID_CACHE = {}

# A passed `zero_sudo_verify_service_uid(uid, xml_id)` is cached per worker process in `_VERIFIED_UIDS`, keyed by
# (dbname, uid, xml_id) and stamped with the registry's 'default' cache sequence. `service_check_dirty.py` calls
# `registry.clear_cache()` on writes to res.users / res.groups that can change the verdict; Odoo bumps the sequence
# through the database at commit and every worker's `check_signaling()` adopts it, so every stamp goes stale in
# EVERY worker. Only passes are stored; a failed check raises and is never cached.
# A transaction that itself wrote res.users / res.groups is marked dirty and re-checks live until it ends.
# Verified by [@ANCHOR: zero_sudo:COMM_test_service_uid_verify_memo]
# Kept as an attribute on the cursor, not in `cr.cache`: Odoo clears `cr.cache` on every savepoint rollback, which
# would forget a write the transaction made earlier. Commit and rollback of the transaction reset it.
_DIRTY_ATTR = "_zero_sudo_service_check_dirty"
_RESET_ATTR = "_zero_sudo_service_check_reset_registered"
_VERIFIED_UIDS = {}


def mark_service_check_dirty(cr):
    # [@ANCHOR: zero_sudo:svc_check_mark_dirty]
    """This transaction wrote a res.users / res.groups row: check live until the transaction ends."""
    setattr(cr, _DIRTY_ATTR, True)
    _register_memo_reset(cr)


def _reset_memo(cr):
    # [@ANCHOR: zero_sudo:svc_check_reset_memo]
    setattr(cr, _DIRTY_ATTR, False)


def _register_memo_reset(cr):
    # [@ANCHOR: zero_sudo:svc_check_register_reset]
    if not cr.__dict__.get(_RESET_ATTR, False):
        setattr(cr, _RESET_ATTR, True)

        def reset():
            _reset_memo(cr)
            setattr(cr, _RESET_ATTR, False)

        cr.postcommit.add(reset)
        cr.postrollback.add(reset)


# [@ANCHOR: zero_sudo_security_utils_zero_sudo_security_utils]
class ZeroSudoSecurityUtils(models.AbstractModel):
    _name = "zero_sudo.security.utils"
    _description = (
        "Centralized Security and "
        "Privilege Utilities"
    )
    name = fields.Char(string="Name", default=lambda self: self._description)

    def _register_hook(self):
        # [@ANCHOR: zero_sudo:register_hook_preload_service_uids]
        super()._register_hook()
        self._preload_service_uid_cache()

    @api.model
    def _preload_service_uid_cache(self):
        # [@ANCHOR: zero_sudo:preload_service_uid_cache]
        """
        Design requirement: load the service user-IDs into a hash table at start-up, with
        database initialization saving them before the program even starts.

        `_register_hook()` runs exactly once per registry build (see `odoo/modules/loading.py`'s
        own STEP 9, `for model in env.values(): model._register_hook()`) ; this fires for
        an AbstractModel like this one, not just concrete models (`env.values()`
        iterates every registered model regardless of kind). On this deployment specifically
        (`db_name` set in `/etc/odoo/odoo.conf`, real prefork `workers`), that registry build
        happens once in the master process via `preload_registries()` BEFORE any worker forks and
        starts accepting connections, so this cache is populated before the server starts serving
        traffic, and every forked worker inherits the already-populated dict for free
        via fork() copy-on-write. The "database initialization" half of the requirement is
        already structurally guaranteed by Odoo's own module-loading order: every service
        account's `res.users` row and its `ir.model.data` xml_id come from a module's own
        `noupdate="1"` XML data, loaded during that same module's install/update, which always
        completes before `_register_hook()` ever runs for that registry -- there is no separate
        "database initialization" step this needs to wait for.

        Deliberately caches ONLY the xml_id -> uid RESOLUTION (`ir_model_data`'s `res_id`), never
        the runtime safety verdict (active / is_service_account / no privilege-escalation) --
        that resolution is genuinely immutable once a `noupdate="1"` data record installs, but the
        safety verdict can change at any time a real admin disables a compromised account or
        changes a group grant, and this codebase's whole Zero-Sudo mandate depends on that check
        never going stale. `_get_service_uid()` below always re-verifies live on every single
        call, cache hit or not -- this cache exists purely to skip the (comparatively expensive,
        genuinely static) `ir_model_data` lookup on a hit, never to skip the safety check itself.
        """
        global _SERVICE_UID_CACHE
        dbname = self.env.cr.dbname
        self.env.cr.execute(
            "SELECT d.module || '.' || d.name, d.res_id "
            "FROM ir_model_data d "
            "JOIN res_users u ON u.id = d.res_id "
            "WHERE d.model = 'res.users' AND u.is_service_account = true"
        )
        # Keyed by (dbname, xml_id) -- see _SERVICE_UID_CACHE's own module-level comment for why.
        # Drop only THIS database's own previously-cached entries (preserving the original
        # "full refresh on every _register_hook()" semantics -- a service account uninstalled
        # since the last preload must not linger in the cache) before merging in the freshly
        # queried set, WITHOUT touching any OTHER database's own entries a worker process may
        # already have cached from a different registry build.
        fresh = {(dbname, xml_id): uid for xml_id, uid in self.env.cr.fetchall()}
        _SERVICE_UID_CACHE = {
            k: v for k, v in _SERVICE_UID_CACHE.items() if k[0] != dbname
        }
        _SERVICE_UID_CACHE.update(fresh)
        _logger.info(
            "zero_sudo: preloaded %d service-account UID(s) for database '%s' into the "
            "in-process hash table.",
            len(_SERVICE_UID_CACHE),
            dbname,
        )

    @api.model
    def _get_deterministic_hash(self, input_string):
        # [@ANCHOR: zero_sudo:COMM_deterministic_hash]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_get_crypto_secret]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_story_deterministic_hash]
        """
        Generates a high-speed, deterministic 32-bit integer hash.
        Used primarily for PostgreSQL advisory locks (pg_advisory_xact_lock).
        """
        if not isinstance(input_string, str):
            input_string = str(input_string)
        return (
            int(hashlib.sha256(input_string.encode("utf-8")).hexdigest()[:8], 16)
            % 2147483647
        )

    def _verify_service_uid_live(self, uid, xml_id):
        # [@ANCHOR: zero_sudo:svc_verify_live]
        with self.env.cr.savepoint(flush=False):
            self.env.cr.execute("SELECT zero_sudo_verify_service_uid(%s, %s)", (uid, xml_id))  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_get_service_uid_sql_verify]  # fmt: skip

    def _verified_service_uid(self, uid, xml_id):
        # [@ANCHOR: zero_sudo:svc_verified_process_cache]
        """Live check, remembered per process on success only (a raise is never cached)."""
        registry = self.env.registry
        stamp = (id(registry), registry.cache_sequences.get("default"))
        key = (self.env.cr.dbname, uid, xml_id)
        if _VERIFIED_UIDS.get(key) == stamp:
            return True
        self._verify_service_uid_live(uid, xml_id)
        _VERIFIED_UIDS[key] = stamp
        return True

    @api.model
    def _get_service_uid(self, xml_id):
        # [@ANCHOR: zero_sudo:COMM_get_service_uid]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_get_service_uid]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_ham_onboarding:test_otp_mail_template]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_story_secure_escalation]

        if not xml_id or not isinstance(xml_id, str) or "." not in xml_id:
            raise AccessError(
                _("Invalid XML ID format: %s. " "Expected 'module.name'.") % xml_id
            )

        # STRICT ZERO-SUDO MANDATE: Resolve and verify via optimized Postgres procedure
        # [@ANCHOR: zero_sudo:COMM_get_service_uid_sql_resolve]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_COMM_test_get_service_uid_sql_resolve]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_get_service_uid_sql_verify]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_privilege_escalation_block_sql]

        # `zero_sudo_get_service_uid()`/`zero_sudo_verify_service_uid()`
        # (the SQL procedures below) do a real Postgres `RAISE EXCEPTION` when the requested
        # account genuinely doesn't exist, is disabled, or isn't a service account -- that
        # propagates through `odoo/sql_db.py`'s `Cursor.execute()` (which logs and
        # unconditionally re-raises) as a raw `psycopg2.errors.
        # RaiseException`, NOT `odoo.exceptions.AccessError`. Every caller
        # across this codebase that wraps a `_get_service_uid()` call in
        # `except AccessError` (written to handle exactly this "service
        # account not found/misconfigured" case) would be catching the wrong
        # type for it (`zero_sudo/tests/test_security_utils.py` has to catch
        # `(AccessError, UserError, psycopg2.errors.RaiseException)` around
        # calls into this exact helper). Translating it here, once, makes
        # every existing `except AccessError` call site work correctly
        # without touching each one individually. The `with
        # self.env.cr.savepoint():` is load-bearing, not decorative: a raw
        # `RAISE EXCEPTION` aborts the whole current transaction, not just
        # this call -- without a savepoint to roll back to, the caller's
        # own `except AccessError` would catch the re-raised exception
        # below just fine, but its very next SQL statement (a fallback
        # query, or anything else in the same transaction) would then
        # raise `InFailedSqlTransaction` uncaught.
        #
        # Cache-hit/miss split (see _preload_service_uid_cache()'s own docstring for
        # the full "why"): a cache hit skips straight to the live safety-verify half
        # (zero_sudo_verify_service_uid), keyed on the already-known uid -- the SAME live check
        # as on a miss, just without re-resolving the xml_id via ir_model_data first. A cache miss
        # (a service account that didn't exist yet when this worker's own registry loaded --
        # e.g. a module installed without a restart) falls back to the original, unchanged,
        # full resolve-and-verify function, and deliberately does NOT write the result back into
        # the module-level cache: that cache is not transaction-scoped, so a value written from
        # inside a test (or any other) transaction that later rolls back would otherwise leak
        # into every subsequent call in this same worker process. A genuine miss is rare enough
        # that paying the full resolve cost again next time is the safe trade.
        # Keyed by (dbname, xml_id) -- see _SERVICE_UID_CACHE's own module-level comment
        # (a bare xml_id key would collide across databases in a
        # multi-database deployment).
        uid = _SERVICE_UID_CACHE.get((self.env.cr.dbname, xml_id))
        try:
            # [@ANCHOR: zero_sudo:COMM_get_service_uid_no_transaction_flush]
            # Tested by [@ANCHOR: zero_sudo:COMM_test_get_service_uid_no_transaction_flush]
            # Flush through THIS env and open the savepoint without its own flush. The default
            # `savepoint()` calls `cr.flush()` -> `Transaction.flush()`, which flushes the
            # transaction's `default_env`; a public request has none yet while tenant_sites'
            # `ir.http._match` resolves its service account, before authentication gives the
            # request a user, so Odoo logged "Missing default_env, flushing as public user" and
            # looked up base.public_user, on every public request (millions a day on hams1). The
            # procedure below only SELECTs, so the one thing the flush buys is that a pending ORM
            # write to the service user (active, groups) is visible to it, and `flush_all()` on
            # this env does exactly that.
            self.env.flush_all()
            cr = self.env.cr
            if uid is not None:
                if cr.__dict__.get(_DIRTY_ATTR, False):
                    self._verify_service_uid_live(uid, xml_id)
                else:
                    self._verified_service_uid(uid, xml_id)
            else:
                with self.env.cr.savepoint(flush=False):
                    self.env.cr.execute("SELECT zero_sudo_get_service_uid(%s)", (xml_id,))  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_get_service_uid_sql_resolve]  # fmt: skip
                    uid = self.env.cr.fetchone()[0]
        except psycopg2.errors.RaiseException as e:
            raise AccessError(
                _("Service account resolution failed for '%s': %s") % (xml_id, e)
            ) from e
        return uid

    @api.model
    # [@ANCHOR: zero_sudo:get_service_env]
    def _get_service_env(self, xml_id, context=None):
        """
        Returns a new Environment running strictly under the context of the specified
        service account.
        """
        uid = self._get_service_uid(xml_id)
        service_record = self.with_user(uid)
        # ADR-0083: with_user() swaps the acting uid but otherwise inherits whatever
        # allowed_company_ids the CALLER's own ambient context already had --
        # which can mismatch this service account's own company scope (every
        # service account here is scoped to base.main_company only, while
        # ADR-0083 documents this project's real deployment shape as
        # decentralized requests running under dynamically provisioned child
        # companies). Reset to the impersonated account's own default
        # company via .with_company(), the architecturally mandated
        # abstraction (ADR-0083 decision 1) -- not a manual
        # allowed_company_ids context injection.
        #
        # .with_company() alone is NOT enough here: its own real semantics
        # are "switch to this company IN ADDITION to whatever's already
        # allowed" (it inserts/reorders, it doesn't replace), confirmed
        # directly -- a caller whose own ambient context already carried a
        # DIFFERENT company (e.g. a child company from ADR-0083's own
        # decentralized request shape) would still have BOTH companies in
        # the resulting allowed_company_ids, and the service account isn't
        # authorized for the caller's leftover one, so simply touching
        # env.company on the result raises AccessError -- a real, different
        # failure mode from the one this fix set out to close, caught by
        # this function's own regression test. Clear the inherited context
        # first so .with_company() starts from a clean slate and actually
        # resets to a single company, rather than accumulating one.
        # Drop the key from the context rather than assigning one: ADR-0083's burn-list rule forbids
        # manually injecting allowed_company_ids via with_context, and removal injects nothing.
        base_env = service_record.env
        clean_ctx = {k: v for k, v in base_env.context.items() if k != "allowed_company_ids"}
        service_record = service_record.with_env(base_env(context=clean_ctx))
        env = service_record.with_company(service_record.env.user.company_id).env
        ctx = dict(env.context)
        ctx["mail_notrack"] = True
        if context:
            ctx.update(context)
        env = env(context=ctx)
        return env

    @api.model
    # [@ANCHOR: zero_sudo:ground_truth_ids]
    def _ground_truth_ids(self, model_name, domain, svc_uid):
        """
        Returns the literal set of ids matching `domain` on `model_name`,
        bypassing both ir.model.access and ir.rule entirely -- used ONLY as
        a comparison baseline by `_erase_via_service_account` below, never to
        perform the actual mutation.

        Deliberately NOT `.sudo()` (forbidden platform-wide, see MASTER_01):
        `.sudo()` changes `self.env.su` for the whole call, which is far
        broader than this needs and is exactly the AST shape the zero-sudo
        linter exists to catch. `Model._search(domain, bypass_access=True)`
        is Odoo's own, narrower, documented mechanism for the same thing --
        see odoo/orm/models.py's `_search()` docstring ("controls whether or
        not permissions should be checked on the model and record rules
        should be applied") -- scoped to exactly this one query, returning a
        `Query` whose `.get_result_ids()` executes the resulting SQL
        directly (odoo/tools/query.py), with no ORM-level access check
        anywhere in the path. A groupless "ground truth" service account
        was considered and rejected: it would dodge ir.rule but still trip
        the model-level ir.model.access.csv check `_search()` performs for
        any model that (correctly) has no public/groupless access grant,
        which is most of the models this utility is called for.
        """
        # Run as the service account: `bypass_access` skips model and rule checks but not the field-group check, so
        # a caller without a restricted field's groups (a cron, a public-user test) must not break the baseline.
        return set(self.env[model_name].with_user(svc_uid)._search(domain, bypass_access=True).get_result_ids())

    @api.model
    # [@ANCHOR: zero_sudo:erase_via_service_account]
    def _erase_via_service_account(self, model_name, domain, service_xml_id):
        """
        Hard-deletes every record matching `domain` on `model_name`, acting as the
        named service account -- but first verifies that account's own search()
        visibility for this domain matches ground truth (see `_ground_truth_ids`
        above, which bypasses every ir.rule/ir.model.access check, used ONLY to
        compare counts -- the actual delete below still goes through the service
        account's own real ACLs, per MASTER_02: GDPR erasure must impersonate the
        service account, not bypass access around it).

        Exists because a service account's group memberships can pick up an
        UNRELATED, restrictive ir.rule scoped to one of its groups -- e.g. a GDPR
        erasure account deliberately holding base.group_user for one documented,
        unrelated reason can incidentally match some other module's "your own
        records only" rule on base.group_user, and never see anyone else's data.
        Seen in ham_relay_bridge: this silently made GDPR erasure of relay
        nodes a permanent no-op, with zero errors anywhere, unless a test checks
        the actual outcome instead of just that the call didn't raise.

        Raises AccessError instead of silently deleting a partial (or empty)
        subset -- for GDPR erasure specifically, silently under-deleting is a
        worse failure than a loud one.

        Does NOT catch the sibling failure mode where the account CAN see the
        records but the target model's own unlink() has an unrelated,
        hand-rolled business-logic gate (e.g. website_forum's karma-based
        can_unlink) -- that needs `.sudo()` chained onto the already-
        impersonated recordset at the call site (env.is_admin() checks env.su,
        which sudo() sets, without changing which account is doing the
        deleting), not a visibility check. See ham_forum_extension's res_users.py
        for that pattern.
        """
        svc_uid = self._get_service_uid(service_xml_id)
        # Deliberately unbounded: a partial/limited comparison here would
        # silently under-delete, exactly the failure mode this function
        # exists to catch loudly instead. See the docstring above.
        scoped = self.env[model_name].with_user(svc_uid).search(domain)  # audit-ignore-search
        real_ids = self._ground_truth_ids(model_name, domain, svc_uid)
        scoped_ids = set(scoped.ids)
        if scoped_ids != real_ids:
            missing_ids = sorted(real_ids - scoped_ids)
            # Reading a service account's login for the error message alone
            # doesn't need to go through the ORM's own access control (and
            # a groupless/narrow account may not even have model-level
            # access to res.users) -- a direct, parameterized SQL read of a
            # display string is not the SQLi-shaped or privilege-shaped
            # thing either the zero-sudo or the SQLi-prevention rule exists
            # to catch.
            self.env.cr.execute("SELECT login FROM res_users WHERE id = %s", (svc_uid,))  # audit-ignore-sql: display string only, not a privilege check -- see docstring above  # fmt: skip
            row = self.env.cr.fetchone()
            svc_login = row[0] if row else str(svc_uid)
            raise AccessError(
                _(
                    "Service account '%(login)s' can only see %(scoped)d of "
                    "%(real)d matching %(model)s record(s) for this erasure "
                    "(missing ids: %(missing)s). This usually means the "
                    "account's own groups incidentally match an unrelated "
                    "restrictive ir.rule on this model -- check every ir.rule "
                    "scoped to any of its groups, not just ones written "
                    "specifically for it."
                )
                % {
                    "login": svc_login,
                    "scoped": len(scoped_ids),
                    "real": len(real_ids),
                    "model": model_name,
                    "missing": missing_ids,
                }
            )
        if scoped:
            scoped.unlink()
        return sorted(real_ids)

    @api.model
    # [@ANCHOR: zero_sudo:get_trusted_client_ip]
    def _get_trusted_client_ip(self, request_obj=None):
        """
        Returns the real client IP for the current (or given) request,
        trusting Cloudflare's own CF-Connecting-IP/X-Forwarded-For headers
        ONLY when the request's actual transport-level peer is loopback.

        This deployment is Cloudflare-Tunnel-only (cloudflared and the Odoo
        HTTP server always run on the same host; see
        docs/bug_hunt_claims/hams_open/cloudflare/models/claims/cf_get_request_context.md
        for this trust boundary): a loopback remote_addr IS the tunnel,
        so its injected headers are genuine. Any other remote_addr means
        the request did NOT arrive via the tunnel -- these headers are then
        attacker-controlled (any client can set them on a raw request) and
        MUST be ignored entirely, falling back to the real transport peer
        address instead. If this deployment shape ever changes (a website
        moves to classic direct-Cloudflare-proxy instead of Tunnel), this
        function needs a per-website deployment-mode check instead of a
        single global loopback test -- see the claim file above.

        :param request_obj: an already-unwrapped request object (for
            testing, or a caller that already has one); defaults to the
            real current request via odoo.http.request.
        :return: the real client IP as a string, or None if there is no
            active request at all.
        """
        if request_obj is None:
            if not request:
                return None
            request_obj = request._get_current_object()

        remote_addr = request_obj.httprequest.remote_addr
        if not is_loopback_peer(remote_addr):
            # Not proxied through our own Tunnel -- CF-*/X-Forwarded-For
            # headers here are unverifiable and must not be trusted.
            return remote_addr

        cf_ip = request_obj.httprequest.headers.get("CF-Connecting-IP")
        if cf_ip:
            return cf_ip.strip()
        fw_ip = request_obj.httprequest.headers.get("X-Forwarded-For")
        if fw_ip:
            # The LAST entry: our own proxy appended it. The earlier entries are whatever the visitor sent.
            return fw_ip.split(",")[-1].strip()
        return remote_addr

    @api.model
    # [@ANCHOR: zero_sudo:ensure_executable]
    def _ensure_executable(self, cmd_name, svc_xml_id=None, pkg_name=None):
        """
        Resolves an executable in the system PATH.
        If not found, and binary.manifest exists, attempts to dynamically install it.
        """
        path = shutil.which(cmd_name)
        if path:
            return path

        if svc_xml_id:
            env_svc = self._get_service_env(svc_xml_id)
            return env_svc["binary.manifest"].ensure_executable(cmd_name)

        pkg = pkg_name or cmd_name
        raise UserError(
            _(
                "Missing dependency: '%s'. "
                "Please install via OS package manager "
                "(e.g., 'apt-get install %s')."
            )
            % (cmd_name, pkg)
        )

    @api.model
    # [@ANCHOR: zero_sudo:resolve_dependency_cycle]
    def _resolve_dependency_cycle(self, dependency_module, required=False):
        """
        Verifies `dependency_module` is actually installed, for a caller
        whose own module cannot declare a real 'depends' entry on it --
        that would close a dependency cycle (Odoo's module loader cannot
        install a graph with one; see
        hams_shared/tools/check_dependency_cycles.py). The relationship
        must be pre-declared in the calling module's own __manifest__.py,
        under a 'depends_cycle' list -- resolved here from the Python
        call stack, not from a caller-supplied string, so this can't be
        used to silently probe an arbitrary, undeclared module. That
        keeps the manifest the one place this relationship is
        documented, and lets check_dependency_cycles.py verify each
        'depends_cycle' entry is honest (i.e. that hard-depending on it
        really would create a cycle, not just that someone preferred to
        skip declaring it).

        :param dependency_module: the technical name of the module whose
            installation state to check.
        :param required: if True, raise UserError instead of returning
            False when the dependency is absent -- for call sites where
            proceeding without it would be worse than failing loudly.
            Callers that can reasonably degrade (e.g. skip an optional
            UI feature) should leave this False and check the return
            value themselves, logging why they degraded.
        :return: True if installed, False if not (and required=False).
        :raises UserError: if the calling module can't be identified, or
            if it didn't declare `dependency_module` in its own
            'depends_cycle'. Both are the caller's own bug, not a
            "dependency missing" case -- fail fast rather than silently
            treat an unverifiable declaration as though it were fine.
        """
        calling_module = self._caller_module_name()
        if not calling_module:
            raise UserError(
                _(
                    "Could not determine the calling module for "
                    "_resolve_dependency_cycle('%s'); refusing to proceed "
                    "without verifying its 'depends_cycle' declaration."
                )
                % dependency_module
            )
        manifest = odoo_get_manifest(calling_module)
        declared = manifest.get("depends_cycle") or []
        if dependency_module not in declared:
            raise UserError(
                _(
                    "%(caller)s must declare '%(dep)s' in its own "
                    "__manifest__.py 'depends_cycle' list before "
                    "resolving it as a soft dependency."
                )
                % {"caller": calling_module, "dep": dependency_module}
            )

        installed = dependency_module in self.env.registry._init_modules
        if not installed and required:
            raise UserError(
                _(
                    "This feature requires the '%s' module, which is not "
                    "installed."
                )
                % dependency_module
            )
        return installed

    # [@ANCHOR: zero_sudo:caller_module_name]
    def _caller_module_name(self):
        """
        The technical module name that owns the Python file of whichever
        code called into _resolve_dependency_cycle (walks up the call
        stack past this file itself, then up the directory tree from
        that caller's file to the nearest __manifest__.py). Returns None
        if it can't be determined (e.g. called from an interactive
        shell) -- _resolve_dependency_cycle treats that as a failure
        rather than skipping the manifest-declaration check.
        """
        this_file = os.path.abspath(__file__)
        for frame_info in inspect.stack():
            if not os.path.isfile(frame_info.filename):
                # Not a real source file on disk -- e.g. "<stdin>" or
                # "<console>" for an interactive shell (python3 REPL,
                # `odoo shell`), "<string>" for exec()'d code, "<stdin>"
                # for `python3 -c`. A real source file's frame filename
                # is already an absolute path from Python's own import
                # machinery, so it's already a real file at this point;
                # only these pseudo-frames fail this check. This must
                # run BEFORE os.path.abspath() below: abspath() silently
                # resolves a bare pseudo-name like "<stdin>" against the
                # current working directory (into "<cwd>/<stdin>"),
                # which would make the directory walk below start from
                # cwd and misattribute the call to whatever module cwd
                # happens to be inside -- an operator- or
                # attacker-influenced coincidence, not a real signal of
                # which module's code actually made the call. Treat
                # this the same as any other indeterminate caller.
                break
            caller_file = os.path.abspath(frame_info.filename)
            if caller_file == this_file:
                continue
            current = os.path.dirname(caller_file)
            while current and current != os.path.dirname(current):
                if os.path.isfile(os.path.join(current, "__manifest__.py")):
                    return os.path.basename(current)
                current = os.path.dirname(current)
            break
        return None

    @api.model
    # [@ANCHOR: zero_sudo:is_test_mode]
    def _is_test_mode(self):
        """
        Whether env.cr.commit() would be unsafe or meaningless right
        now: either forbidden outright (plain TransactionCase --
        including this codebase's own HamsTransactionCase, which is
        what most of this codebase's tests use -- patches an ordinary
        cursor's `.commit` to a `forbidden` function that raises), or a
        harmless no-op that never reaches the real database (HttpCase's
        TestCursor.commit() only closes the current savepoint and clears
        hooks -- see odoo/tests/test_cursor.py -- it never issues a real
        SQL COMMIT). Either way, code that would otherwise commit
        directly, or hand off to a background thread that opens its own
        separate DB connection, needs to know that this transaction's
        uncommitted data would be invisible or inconsistent to anyone
        else looking at the database right now.

        Replaces an older idiom, flagged as dead code by
        hams_shared/tools/check_registry_test_cr_usage.py, that read a
        registry attribute which has never actually existed in this
        installed Odoo version -- that check always evaluated to False,
        silently skipping its own guard.

        Confirmed empirically, not assumed, across two wrong first
        attempts: checking only `type(self.env.cr).__name__ ==
        "TestCursor"` covers HttpCase but silently returns False for
        plain TransactionCase (which never uses TestCursor at all);
        checking `odoo.modules.module.current_test or
        tools.config['test_enable']` is process-wide, not per-cursor, so
        it would also incorrectly return True inside zero_sudo's own
        RealTransactionCase tests (see
        zero_sudo/tests/real_transaction.py), which deliberately swap in
        a real, unpatched cursor via `db_connect(...).cursor()`
        specifically so their test bodies can exercise genuine
        commit/rollback behavior. The check below is scoped to that
        cursor's own actual behavior, so it correctly returns False
        there -- callers proceed exactly as they would outside a test,
        which is the point of that harness.

        :return: True if committing this cursor right now would either
            raise or silently do nothing real; False otherwise
            (including inside a RealTransactionCase test).
        """
        cr = self.env.cr
        return type(cr).__name__ == "TestCursor" or cr.commit.__name__ == "forbidden"

    @api.model
    def _invalidate_model_cache(self, model_name):
        """
        Securely invalidates the entire cache for a specific model.
        This allows non-administrative users (with proper ACLs) to trigger
        cache clearing for models they own/manage without needing sudo().
        """
        # [@ANCHOR: zero_sudo:COMM_invalidate_model_cache]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_invalidate_model_cache]
        if not model_name:
            return

        self.env[model_name]

        # Check if the current user has access to the model
        if not self.env.user.has_group("base.group_system"):
            try:
                self.env[model_name].check_access("write")
            except AccessError:
                raise AccessError(
                    _(
                        "Security Alert: You do not have permission "
                        "to invalidate the cache for model '%s'."
                    )
                    % model_name
                )

        # This deliberately does not escalate to a dedicated
        # "zero_sudo.cache_invalidation_service_internal" service account to
        # call `env_svc.registry.clear_cache()`: that call (a) needs no
        # privileged uid at all (it's a pure in-process operation, no ORM
        # access check anywhere in it), and (b) with no arguments clears only
        # Odoo's own 'default' `tools.ormcache` bucket for EVERY model in the
        # registry, not `model_name` specifically -- so the access check
        # above (write access to ONE model) would never match the real blast
        # radius (a full-registry cache clear). This function's name and
        # docstring promise a model-SCOPED invalidation;
        # `invalidate_model_cache()` (imported above, from
        # distributed_redis_cache.redis_cache; also used by _set_kv() below)
        # provides that: it clears exactly this worker's own Redis +
        # local-fallback entries for `model_name` alone.
        # `_notify_cache_invalidation()` below is what extends that to every
        # OTHER worker.
        invalidate_model_cache(self.env, model_name)
        self._notify_cache_invalidation(model_name, "CLEAR_ALL")

        # Log the invalidation event
        facility_env = self._get_service_env("zero_sudo.odoo_facility_service_internal")
        facility_env["zero_sudo.security.log"].create(
            {
                "user_id": self.env.user.id,
                "reason": "cache_invalidation",
                "login": f"Model: {model_name}",
            }
        )

    @api.model
    def _notify_cache_invalidation(self, model_name, key_value):
        # [@ANCHOR: zero_sudo:COMM_coherent_cache_signal]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_coherent_cache_signal]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_coherent_cache_signal_batch]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_story_cache_signaling]
        """
        Signals every OTHER worker process (not just this one) that
        `model_name`'s own cached entries are stale, via Postgres NOTIFY.

        It delegates to `notify_model_invalidation()` (imported above, from
        distributed_redis_cache.redis_cache), which uses the channel and
        payload the real listener expects: the only listener,
        `distributed_redis_cache/daemons/cache_manager.py`, LISTENs on the
        channel named by its `PG_CHANNEL` constant
        (`"distributed_cache_invalidation"`) and expects a JSON payload
        (`{"model": ..., "dbname": ...}`; it calls `json.loads(payload)`
        immediately on receipt, then publishes it to Redis pub/sub
        verbatim). A plain colon-joined string on a different channel (for
        example `pg_notify("cache_invalidation", f"{model_name}:{key_value}")`)
        would be a silent no-op for cross-worker purposes: nothing LISTENs on
        that channel, and pg_notify itself always "succeeds" from the
        sender's perspective regardless of whether anyone is listening.

        Callers such as `blog_post.py` and `edge_routing/{domain,routing_mixin}.py`
        rely on this function alone for cross-worker cache coherency, so a
        blog post's URL/publish-state change or a custom-domain/routing
        change must reach every OTHER worker process's in-memory L1 cache
        (`distributed_redis_cache/redis_cache.py`'s `_local_cache`, checked
        BEFORE Redis on every `@distributed_cache()` read); otherwise that
        worker would keep serving stale content until its own 24h Redis TTL
        boundary or a restart. `user_websites/models/website_page.py`
        additionally calls `notify_model_invalidation()` and `pg_notify`
        inline right after this function; that duplication is redundant
        rather than load-bearing and could be removed there.

        `notify_model_invalidation()` also validates `model_name not in env`.
        The previous per-key/per-batch granularity (`key_value`, chunked via
        `unnest()` for a list) was never consumed downstream -- the real
        daemon+Redis pipeline only operates at MODEL granularity -- so a
        single whole-model signal loses
        no real capability; `key_value` is kept as a required argument
        (still enforced as "don't fire for a falsy invalidation target")
        purely to avoid changing every real call site's own signature.
        """
        if not model_name or not key_value:
            return
        notify_model_invalidation(self.env, model_name)

    @api.model
    # [@ANCHOR: zero_sudo:get_param_read_whitelist]
    def _get_param_read_whitelist(self):
        """Returns the list of system parameters allowed to be read via Zero-Sudo."""
        return [
            # A real, deliberate, per-deployment operational switch -- set
            # only on a dev/staging/CI host that actually runs the SW tour
            # tests, never on a real production host -- for whether
            # sw.js/shack_sw.js serve their TEST_*/postMessage-driven test
            # hooks at all. Deliberately NOT keyed off Odoo's own
            # test_enable flag: the project forbids automatic test/prod
            # behavior branching, because it lets code pass tests by taking a
            # different path than production does (see
            # ham_repeater_dir/models/ham_repeater_import.py's own comment on
            # the same rule) -- this is instead an explicit,
            # human-set config value, the same pattern as any other
            # deployment-scoped feature flag, not something that silently
            # differs just because a test happens to be running.
            "caching.enable_sw_test_hooks",
            "distributed_redis_cache.redis_host",
            "distributed_redis_cache.redis_password",
            "distributed_redis_cache.redis_pass",
            "distributed_redis_cache.redis_port",
            "distributed_redis_cache.test_integration_active",
            "web.base.url",
            "ham_dns.base_domain",
            # The real stored key (see res_config_settings.py's
            # pdns_default_ip field, config_parameter="ham_dns.default_a_record_ip")
            # -- not "ham_dns.default_ip", a key nothing reads or writes.
            "ham_dns.default_a_record_ip",
            "content_security_policy.report_uri",
            "backup_management.rmq_host",
            "backup_management.rmq_user",
            "backup_management.rmq_pass",
            "rabbitmq.user",
            "rabbitmq.pass",
            "rabbitmq.host",
            "rabbitmq.port",
            "rabbitmq.vhost",
            "caching.safe_quota_mb",
            "cloudflare.last_static_mtime",
            # A plain boolean progress flag ("have we run initial route
            # provisioning for this tunnel yet"), not a secret -- same
            # category as cloudflare.last_static_mtime immediately above.
            "cloudflare.tunnel.provisioned",
            # The trusted-peer allow-list (cloudflare/models/trusted_ip_ranges.py): public CIDR ranges,
            # an admin-entered addition list, and a timestamp -- configuration, not secrets, the same
            # category as the cloudflare.* keys above. cloudflare reads and writes them as its own service
            # account, so where ham_base's ir.config_parameter override is installed (hams.com), a key
            # missing from this list made every Settings save (set_values() republishes the list) and the
            # daily refresh cron raise "Service accounts MUST NOT read core system parameters".
            "cloudflare.trusted_ip_ranges_auto",
            "cloudflare.trusted_ip_ranges_custom",
            "cloudflare.trusted_ip_ranges_last_refreshed",
            # The admin's explicit opt-in to trusting Cloudflare's published ranges at all (off by default on a
            # Tunnel-only deployment). Read by the same service account on every Settings save, every refresh
            # cron tick, and every non-loopback CF-* trust check; written only by an administrator, so
            # readable but deliberately not service-writable.
            "cloudflare.trust_non_tunnel_peers",
            "pager_duty.helpdesk_model",
            "user_websites.company_abuse_email",
            "user_websites.max_sites_per_user",
            "user_websites.max_pages_per_site",
            "user_websites.allow_custom_domains",
            "user_websites.allow_html_embed",
            "user_websites.docs_installed",
            "user_websites_seo.docs_installed",
            "user_websites.global_website_page_limit",
            # Same shape as global_website_page_limit immediately above --
            # a non-secret quota default blog.blog/blog.post's own create()
            # overrides need to read as the acting (non-admin) user.
            "user_websites.global_blog_limit",
            "user_websites.global_blog_post_limit",
            "content_security_policy.report_url",
            "user_websites.last_digest_id",
            # An HTML disclaimer/preface field (res.config.settings'
            # auxcomm_preface_text), not a secret. The stored key name
            # predates ham_training/ham_training_auxcomm being split into
            # two modules and was never renamed; the field's own
            # config_parameter attribute still defines it this way, so
            # this whitelists the real key rather than renaming it and
            # risking already-configured values. Without this, the
            # /auxcomm/preface page (and therefore /auxcomm/simulator for
            # any user who hasn't already agreed) crashed outright.
            "ham_training_training.preface_text",
            # Core Odoo's own mail-alias setting (e.g. "catchall" in
            # catchall@yourdomain.com), not a secret. Read by
            # sk_processor_wizard.py to build a From address for the
            # Silent Key lockout notification email.
            "mail.catchall.alias",
            # Two more core Odoo mail settings, same reasoning: plain
            # addressing configuration, not secrets.
            "mail.bounce.alias",
            "mail.catchall.domain",
            # Third-party map API credentials (APRS.fi, OpenWeatherMap,
            # AISHub). Genuinely credentials, but read-whitelisting a
            # specific, individually-vetted third-party credential through
            # this controlled path is exactly what this whitelist is for --
            # the same category as the already-whitelisted
            # distributed_redis_cache/rabbitmq passwords above, not a new
            # class of exposure. Used only as a global fallback default
            # when a user hasn't configured their own override key.
            "ham_map.aprs_credential",
            "ham_map.openweathermap_credential",
            "ham_map.aishub_credential",
            # A filesystem path (not a secret) read by pager_check.py.
            "pager_duty.config_dir",
            # A shared HMAC secret used to authenticate inbound requests to
            # /api/v1/pager_duty/domains (domain_api.py, via
            # hmac.compare_digest) -- genuinely sensitive, but this
            # controlled/audited read path is the correct place for it,
            # same reasoning as the credentials above. Previously missing
            # entirely, so every call to that endpoint failed closed with
            # an AccessError before the HMAC check ever ran.
            "pager_duty.domain_api_identity",
            # Plain display text (organization name / mailing address) shown
            # in every outbound notification email's compliance footer
            # (hams_base/views/mail_templates.xml) -- not a secret. Missing
            # entirely before, so every notification email crashed the
            # instant its own render context supplied `company` correctly
            # (see the fixed `env` -> `company.env` bug this whitelist entry
            # accompanies) instead of masking it with an unrelated KeyError.
            "hams_base.compliance_org_name",
            "hams_base.compliance_mailing_address",
            # Launch audit J5-9: plain text shown on /email-policy and /unsubscribe while outgoing email is limited
            # (hams_base/controllers). Empty by default; not a secret.
            "hams_base.email_delivery_notice",
            # hams_rpc_guard/endpoint_gate.py: who may reach Odoo's /xmlrpc, /jsonrpc and /json/2 endpoints
            # (networks, a header name, policy words, local user names). Configuration, not secrets.
            "hams_rpc_guard.allowed_networks",
            "hams_rpc_guard.legacy_access",
            "hams_rpc_guard.trusted_proxies",
            "hams_rpc_guard.client_address_header",
            "hams_rpc_guard.rpc_transport",
            "hams_rpc_guard.unix_peers",
            "hams_rpc_guard.mode",
            "hams_rpc_guard.strict_stock",
            "hams_rpc_guard.managed_authors",
            "hams_rpc_guard.client_cert_header",
            # docs/proposals/CHILD_SAFETY_COMMUNICATIONS_CONSENT.md, section G / Phase 8: the
            # NCMEC CyberTipline mandatory-reporting workflow (hams_helpdesk/models/
            # helpdesk_ticket.py). Same category as pager_duty.domain_api_identity above --
            # genuinely sensitive (username/password are real API credentials, once
            # configured), but hams_open has no per-service-account-scoped secret mechanism of
            # its own (unlike hams_com's ham_base._SERVICE_ALLOWED_KEYS), so this whitelist is
            # the whole gate. Unset by default (no real NCMEC credentials exist yet for this
            # deployment), matching the established "unset by default, warn and no-op" shape
            # ham_communications_consent's own qso_recording_root already uses.
            "hams_helpdesk.ncmec_api_base_url",
            "hams_helpdesk.ncmec_api_username",
            "hams_helpdesk.ncmec_api_password",
            # Not secrets -- hams.com's own designated NCMEC reporting-contact info
            # (admin@hams.com / +1 510-473-7367, for now), seeded by
            # hams_helpdesk/data/ncmec_report_data.xml and read at report-packet-assembly time
            # so it can be updated later without a code change.
            "hams_helpdesk.ncmec_contact_email",
            "hams_helpdesk.ncmec_contact_phone",
            # hams_helpdesk/controllers/github_webhook_api.py's own shared HMAC secret, used to
            # authenticate GitHub's dependabot_alert/workflow_run webhook POSTs (X-Hub-
            # Signature-256, verified via hmac.compare_digest -- see that file's own
            # _verify_github_signature). Same category as pager_duty.domain_api_identity and
            # hams_helpdesk.ncmec_api_username/_password above: genuinely sensitive once
            # configured, but hams_open has no per-service-account-scoped secret mechanism of
            # its own, so this whitelist is the whole gate. Unset by default -- GitHub's own
            # webhook registration is a separate, later step (this route exists and is
            # reachable before any real webhook is ever registered against it) -- matching the
            # established "unset by default, warn and no-op" shape.
            "hams_helpdesk.github_webhook_secret",
            # Not a secret either -- where action_ncmec_report emails the assembled packet while
            # no real NCMEC API credentials exist (so the report action keeps working rather
            # than blocking on that). Defaults to the site owner's own
            # address in code; listed here so it can be reconfigured later without a code change.
            "hams_helpdesk.ncmec_fallback_report_email",
            # Public by nature: the DMCA designated-agent registration number and legal entity name shown on /compliance/dmca
            # (compliance/controllers/main.py). Per-deployment, so they are parameters and not template text.
            "compliance.dmca_registration_number",
            "compliance.dmca_agent_name",
            # hams_helpdesk triage policy settings (operator decisions, so settings): which verdicts quarantine a ticket,
            # how long the new-ticket email is held for the review, whether leaving the Spam stage sends the notice,
            # and the stall alarm threshold. Plain words and numbers.
            "hams_helpdesk.triage_quarantine_verdicts",
            "hams_helpdesk.triage_notify_hold_seconds",
            "hams_helpdesk.triage_notify_on_leaving_spam",
            "hams_helpdesk.triage_stall_seconds",
        ]

    @api.model
    # [@ANCHOR: zero_sudo:get_param_write_whitelist]
    def _get_param_write_whitelist(self):
        """Returns the list of system parameters allowed to be written via Zero-Sudo."""
        return [
            "web.base.url",
            "user_websites_seo.docs_installed",
            "cloudflare.last_static_mtime",
            "cloudflare.tunnel.provisioned",
            # Written by cloudflare's daily refresh cron as its own service account (the admin-entered
            # "custom" list is written by the administrator through Settings, not by a service account).
            "cloudflare.trusted_ip_ranges_auto",
            "cloudflare.trusted_ip_ranges_last_refreshed",
            "caching.safe_quota_mb",
            "user_websites.last_digest_id",
        ]

    @api.model
    def _get_system_param(self, key, default=None):
        # [@ANCHOR: zero_sudo:COMM_get_system_param]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_01_mechanical_secret_block_enforcement]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_story_parameter_whitelisting]
        # THE MECHANICAL SECRET BLOCK
        whitelist = self._get_param_read_whitelist()

        banned_substrings = [
            "secret",
            "key",
            "password",
            "token",
            "auth",
            "crypt",
            "cert",
        ]
        lower_key = key.lower()

        if key not in whitelist:
            # Log the unauthorized access attempt
            facility_env = self._get_service_env(
                "zero_sudo.odoo_facility_service_internal"
            )
            facility_env["zero_sudo.security.log"].create(
                {
                    "user_id": self.env.user.id,
                    "reason": "param_access_denied",
                    "login": key,
                }
            )

            if any(banned in lower_key for banned in banned_substrings):
                raise AccessError(
                    _(
                        "Security Alert: Parameter '%s' matches restricted "
                        "cryptographic patterns and cannot be extracted via Zero-Sudo."
                    )
                    % key
                )
            raise AccessError(
                _(
                    "Security Alert: Parameter '%s' is not in the Zero-Sudo READ "
                    "whitelist. You must explicitly register it in "
                    "zero_sudo/models/security_utils.py."
                )
                % key
            )

        # The whitelist + banned-substring check above IS this function's
        # security boundary -- a key only reaches this point once it's
        # already been vetted. The actual read still goes through the
        # designated config_service_internal account (not sudo()/
        # SUPERUSER_ID, which are forbidden on this platform), but
        # config_service_internal is itself a service account, so it was
        # ALSO subject to ir_config_parameter.py's own, separately
        # maintained _SERVICE_ALLOWED_KEYS gate -- which only recognized a
        # handful of these keys, so every other key whitelisted here (most
        # of distributed_redis_cache.*, backup_management.*, rabbitmq.*,
        # user_websites.*, etc.) was silently getting `default` back
        # instead of the real configured value. Fixed at the source: that
        # gate now also honors this whitelist directly (see
        # ham_base/models/ir_config_parameter.py), so there's one
        # authoritative list instead of two that can drift apart.
        # A secret-bearing key is read fresh every time and never put in Redis or any shared cache.
        if self._is_secret_param_key(key):
            return self._read_system_param(key, default)
        return self._read_system_param_cached(key, default)

    # Substrings that mark a whitelisted parameter as holding a secret ("pass" also catches rabbitmq.pass).
    _SECRET_PARAM_MARKERS = ("secret", "key", "pass", "token", "auth", "crypt", "cert", "credential")

    # [@ANCHOR: zero_sudo:is_secret_param_key]
    @api.model
    def _is_secret_param_key(self, key):
        lower_key = key.lower()
        return any(marker in lower_key for marker in self._SECRET_PARAM_MARKERS)

    # [@ANCHOR: zero_sudo:read_system_param]
    @api.model
    def _read_system_param(self, key, default=None):
        env_svc = self._get_service_env("zero_sudo.config_service_internal")
        return env_svc["ir.config_parameter"].get_param(key, default)

    # [@ANCHOR: zero_sudo:read_system_param_cached]
    @api.model
    @distributed_cache()
    def _read_system_param_cached(self, key, default=None):
        # Only ever called for non-secret keys that passed the whitelist in _get_system_param().
        return self._read_system_param(key, default)

    @api.model
    def _set_system_param(self, key, value):
        # [@ANCHOR: zero_sudo:COMM_set_system_param]
        whitelist = self._get_param_write_whitelist()

        if key not in whitelist:
            # Log the unauthorized write attempt
            facility_env = self._get_service_env(
                "zero_sudo.odoo_facility_service_internal"
            )
            facility_env["zero_sudo.security.log"].create(
                {
                    "user_id": self.env.user.id,
                    "reason": "param_write_denied",
                    "login": key,
                }
            )
            raise AccessError(
                _(
                    "Security Alert: Parameter '%s' is not in the Zero-Sudo WRITE "
                    "whitelist. You must explicitly register it in "
                    "zero_sudo/models/security_utils.py."
                )
                % key
            )

        # See the matching comment in _get_system_param() above.
        env_svc = self._get_service_env("zero_sudo.config_service_internal")
        result = env_svc["ir.config_parameter"].set_param(key, value)
        # _get_system_param reads a non-secret key through _read_system_param_cached: drop the old copy (here and in the other
        # workers), or a cron that reads its own cursor and writes it back keeps reading the first value.
        invalidate_model_cache(self.env, "zero_sudo.security.utils")
        notify_model_invalidation(self.env, "zero_sudo.security.utils")
        return result

    @api.model
    @distributed_cache()
    # [@ANCHOR: zero_sudo:get_kv]
    def _get_kv(self, key):
        env_svc = self._get_service_env("zero_sudo.odoo_facility_service_internal")
        record = env_svc["zero_sudo.kv"].search([("key", "=", key)], limit=1)
        return record.value if record else None

    @api.model
    def _set_kv(self, key, value):
        # [@ANCHOR: zero_sudo:COMM_set_kv_procedure]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_set_kv_procedure]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_COMM_test_set_kv_sql_check]
        # ---
        # Tests [@ANCHOR: zero_sudo:COMM_story_set_kv_procedure]
        """
        High-performance atomic KV update using a single Postgres procedure call.
        Eliminates Python-side existence checks and round-trips.
        """
        self.env.cr.execute("SELECT zero_sudo_set_kv(%s, %s)", (key, value))  # audit-ignore-sql: # Tested by [@ANCHOR: zero_sudo:COMM_test_set_kv_sql_check]  # fmt: skip

        # Ensure changes are visible to other transactions/round-trips.
        # CRITICAL TEST EVASION FIX: We use RealTransactionCase for commit handling natively,
        # so test evasion logic is purged.
        # Native Odoo test environment handles transaction boundaries automatically.

        # Direct SQL bypasses the ORM cache. We must invalidate it.
        self.env["zero_sudo.kv"].invalidate_model()
        # `invalidate_model_cache()` clears THIS worker's own Redis + local-fallback entries
        # immediately (so a same-transaction `_set_kv()` followed by `_get_kv()` never sees a
        # stale value). That alone never reaches any OTHER worker
        # process's own in-memory cache, so `notify_model_invalidation()` also sends the
        # cross-worker pg_notify signal (see _notify_cache_invalidation()'s own docstring for
        # the channel the listener uses); its own local invalidation is deferred to postcommit, which is why the immediate call
        # above is kept rather than replaced by this one.
        invalidate_model_cache(self.env, "zero_sudo.security.utils")
        notify_model_invalidation(self.env, "zero_sudo.security.utils")

    @api.model
    def _get_crypto_secret(self):
        # [@ANCHOR: zero_sudo:COMM_get_crypto_secret]
        # ---
        # # Verified by [@ANCHOR: zero_sudo:COMM_test_get_crypto_secret]
        """
        Retrieves the cryptographic secret without requiring .sudo() or database access.
        Checks environment variables first, then a local file, and falls back to config.
        Deliberately not @distributed_cache(): that decorator stores the result in Redis, and this is the master key.
        """
        # Group `crypto` listed: the store only (SecretNotFound when it lacks the key), never the environment or the file.
        secret = crypto_key_from_store() or os.environ.get("HAMS_CRYPTO_KEY")  # burn-ignore-env
        if not secret:
            try:
                # We check the file strictly if it exists to avoid repeated failed opens
                secret_path = "/var/lib/odoo/hams_crypto.secret"
                if os.path.exists(secret_path):
                    with open(  # audit-ignore-path  # fmt: skip
                        secret_path,
                        "r",
                        # audit-ignore-path: # Tested by [@ANCHOR: zero_sudo:COMM_test_get_crypto_secret]  # fmt: skip
                    ) as f:
                        secret = f.read().strip()
            except OSError as e:
                _logger.warning("Failed to read crypto secret file: %s", e)

        if not secret:
            # Fallback to Odoo's admin password as a last resort entropy source
            secret = tools.config.get("admin_passwd")

        if not secret or secret == "admin":
            # [!] SECURITY: this used to silently substitute the literal
            # string "default_insecure_secret_fallback" here -- a value
            # anyone reading this open-source repo already knows, making
            # every third-party-password Fernet encryption / HMAC signature it
            # backed forgeable/decryptable by anyone on an unconfigured
            # deployment, with no visible failure. Every real caller of
            # _get_crypto_secret() (blog_post.py, user_websites'
            # controllers/main.py) already checks `if not db_secret:` and
            # fails closed -- honor that existing contract instead of
            # inventing a fake secret, so an unconfigured deployment
            # loudly refuses to encrypt/sign rather than doing so
            # insecurely.
            _logger.error(
                "No cryptographic secret is configured (HAMS_CRYPTO_KEY, "
                "/var/lib/odoo/hams_crypto.secret, or a non-default "
                "admin_passwd) -- refusing to fall back to a hardcoded, "
                "publicly-known secret."
            )
            return ""

        return secret
