# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
import grp
import hashlib
import os
import logging
import datetime
import re
import tempfile
from psycopg2 import IntegrityError
from odoo import models, fields, api, _
from odoo.exceptions import UserError, ValidationError, AccessError, ConcurrencyError
from odoo.addons.base.models.res_users import INDEX_SIZE, KEY_CRYPT_CONTEXT
from odoo.addons.zero_sudo import public_rpc

_logger = logging.getLogger(__name__)

# A key is rotated once it is older than this. Shared by the Odoo-side
# cron and the remote self-rotation path so both follow one schedule.
ROTATION_AGE_DAYS = 59
# Lifetime of every key this module mints, unless the registry row sets its own (below).
KEY_LIFETIME_DAYS = 90
# The longest a registry row may ask for. `group_daemon_key_usage_long` (security.xml) allows exactly this.
MAX_KEY_LIFETIME_DAYS = 400

# The directory every key file lives under. Its own mode is KEY_ROOT_DIR_MODE: the owner (the Odoo
# user) has full access, the group may traverse and not list. Daemon accounts that run under their
# own OS account are in that group, so each can open the one key file it is named for (the file's
# group, see os_group) and cannot enumerate or open anyone else's. A subdirectory stays 0700,
# except a family's key directory (KEY_GROUP_DIR_MODE below).
KEY_ROOT_DIR = "/opt/hams/etc/keys"
KEY_ROOT_DIR_MODE = 0o710
KEY_SUBDIR_MODE = 0o700
# A key file handed to an OS group lives in that family's own key directory,
# KEY_ROOT_DIR/<family> for the group hamsd_<family>, owned by the writer (the Odoo user) with the
# family's group and mode 0750 (Bruce, NIGHT_PLAN 226): the writer writes, the one daemon account in
# the group can traverse and read, nobody else can enter. The key root's own group (hams_com) only
# traverses. One directory has one group, so two families never share a directory.
KEY_GROUP_DIR_MODE = 0o750
OS_GROUP_PREFIX = "hamsd_"
# Mode of a key file handed to an OS group: owner read/write, group read.
KEY_FILE_GROUP_MODE = 0o640
# The only group names a registry row may name. The prefix is what keeps a row from pointing a
# key file at a privileged group (hams_com, adm, shadow): one OS account and group per daemon
# family, named hamsd_<family> (docs/proposals/DAEMON_OS_ISOLATION_PLAN.md in hams_com).
OS_GROUP_RE = re.compile(r"^hamsd_[a-z0-9_]{1,24}\Z")


def key_directory_for_group(group):
    """The only directory a key file for the OS group `group` (hamsd_<family>) may live in."""
    # [@ANCHOR: COMM_key_directory_for_group]
    # Verified by [@ANCHOR: COMM_test_key_directory_for_group_names_the_family_directory]
    return os.path.join(KEY_ROOT_DIR, group[len(OS_GROUP_PREFIX):])


# [@ANCHOR: daemon_key_manager_key_registry_daemon_key_registry]
class DaemonKeyRegistry(models.Model):
    """
    Daemon API Key Registry.
    This model is multi-tenant (company-aware) because service accounts and their
    associated API keys are bound to a specific company context. Daemons operating
    for different companies must have separate registry entries to maintain strict
    security isolation.
    """

    _name = "daemon.key.registry"
    _description = "Daemon API Key Registry"

    name = fields.Char(string="Daemon Name", required=True)
    user_id = fields.Many2one(
        "res.users",
        string="Service Account",
        required=True,
        domain=[("is_service_account", "=", True)],
    )
    env_file_path = fields.Char(
        string="Environment File Path",
        required=True,
        help="""
        Absolute path to the protected output directory for this daemon's .env file.
        Must start with /opt/hams/etc/keys/.
        """,
    )
    company_id = fields.Many2one(
        "res.company",
        string="Company",
        required=True,
        default=lambda self: self.env.company,
        help="The company that owns this daemon registry. Service accounts are company-specific.",
    )
    last_rotated = fields.Datetime(string="Last Rotated", readonly=True)
    last_rotation_failed_at = fields.Datetime(
        string="Last Rotation Failure",
        readonly=True,
        help="When the cron last failed to rotate this registry. The cron tries registries that have not just failed "
        "first, so registries that fail on every run cannot keep the others out of its batch of 10.",
    )
    os_group = fields.Char(
        string="OS Group",
        help="""
        Operating-system group of the account the daemon runs as (hamsd_<family>). When set,
        the key file is written 0640 with that group, so that account and no other daemon
        can read it. When empty the file is 0600 and readable only by the Odoo user, as
        before. The Odoo user must be a member of the group (provisioning adds it) and
        the server must have been restarted since; otherwise the write fails and the old
        key file is left untouched.
        """,
    )
    remote_self_rotation = fields.Boolean(
        string="Remote Self-Rotation",
        default=False,
        help="""
        Set for a daemon that runs on a different machine than Odoo. Odoo
        cannot write that machine's key file, so the Odoo-side rotation
        paths (the daily cron, Force Provision All, Rotate Key) skip this
        registry, and the daemon rotates its own key through
        rotate_own_key() over JSON-2 instead.
        """,
    )
    key_lifetime_days = fields.Integer(
        string="Key Lifetime (days)",
        default=0,
        help="""
        0 uses the module's 90-day lifetime. A remote self-rotating daemon whose operator does not
        want it to depend on a rotation window can ask for longer, from 90 up to 400 days (Bruce's
        decision for the pi500-1 FCC ULS key: at least one year). It applies to keys this registry
        mints from now on, and "Apply Key Lifetime" extends the key the daemon holds today. The
        daemon is due to rotate 31 days before its key expires, the same margin as the 59-day
        rotation of a 90-day key. Only a remote self-rotating row may set it: an Odoo-rotated
        key keeps the module's schedule.
        """,
    )
    # Id of the res.users.apikeys row rotate_own_key() issued and the remote
    # daemon has not yet proved it holds. 0 when no rotation is in flight.
    pending_key_id = fields.Integer(readonly=True, copy=False)

    _err_uniq = "The daemon name must be unique per company!"
    _name_company_uniq = models.Constraint(
        "unique(name, company_id)", _err_uniq
    )
    _err_name = "The daemon name cannot be empty."
    _name_not_empty = models.Constraint(
        "CHECK(LENGTH(TRIM(name)) > 0)", _err_name
    )
    _err_path = "The environment file path cannot be empty."
    _chk_path = "CHECK(LENGTH(TRIM(env_file_path)) > 0)"
    _path_not_empty = models.Constraint(_chk_path, _err_path)

    # register_daemon()'s own
    # authorization check only verifies the CALLER is the target service
    # account being registered; uniqueness of env_file_path is enforced by
    # this constraint. Without it, a caller could register_daemon() under a brand-new,
    # never-used daemon_name while setting env_file_path to point at a
    # DIFFERENT, already-registered daemon's real credential file --
    # register_daemon() would create a new registry row and immediately
    # call _rotate_key_and_write_file(), overwriting that other daemon's
    # real .env with the calling account's own (lower-privileged)
    # credentials. Real path is a real filesystem location -- inherently
    # global, not per-company, unlike `name` above -- so this is a plain
    # single-column uniqueness constraint, not company-scoped.
    _err_path_uniq = "This environment file path is already registered to another daemon."
    _path_uniq = models.Constraint("unique(env_file_path)", _err_path_uniq)

    @api.constrains("user_id")
    def _check_user_is_service_account(self):
        # # Tested by [@ANCHOR: COMM_test_security_constraints]

        # [@ANCHOR: COMM_security_constraints_user]
        for record in self:
            if not record.user_id.is_service_account:
                raise UserError(_("The selected user must be a service account."))

    @api.constrains("os_group", "env_file_path")
    def _check_os_group(self):
        # # Tested by [@ANCHOR: COMM_test_os_group_registry_constraint]

        # [@ANCHOR: COMM_security_constraints_os_group]
        for record in self:
            if record.os_group and not OS_GROUP_RE.match(record.os_group):
                msg = _(
                    "The OS group must be a daemon-family group named "
                    "hamsd_<family> (lower-case letters, digits, underscore). Got: %s"
                )
                raise UserError(msg % record.os_group)
            # [@ANCHOR: COMM_security_constraints_os_group_directory]
            # Verified by [@ANCHOR: COMM_test_os_group_registry_directory_constraint]
            if record.os_group and record.env_file_path:
                expected = key_directory_for_group(record.os_group)
                actual = os.path.dirname(os.path.normpath(record.env_file_path))
                if actual != expected:
                    msg = _(
                        "A key file for the OS group %(group)s must be in its own key "
                        "directory %(expected)s, not in %(actual)s."
                    )
                    raise UserError(
                        msg % {"group": record.os_group, "expected": expected, "actual": actual}
                    )

    @api.constrains("env_file_path")
    def _check_env_file_path(self):
        # # Tested by [@ANCHOR: COMM_test_security_constraints]

        # [@ANCHOR: COMM_security_constraints_path]
        mandatory_prefix = "/opt/hams/etc/keys/"
        for record in self:
            if not record.env_file_path:
                continue
            # Ensure path is normalized and check for directory traversal
            if ".." in record.env_file_path.split(os.path.sep):
                msg = _("Security Alert: Directory traversal detected in path.")
                raise UserError(msg)
            path = os.path.normpath(record.env_file_path)

            real_path = os.path.realpath(path)
            if not real_path.startswith(mandatory_prefix):
                msg = _(
                    "Security Alert: The environment file path must "
                    "start with '%s'. (Resolved path: %s)"
                )
                raise UserError(msg % (mandatory_prefix, real_path))

    @api.private
    @api.model
    def register_daemon(
        self, daemon_name, user_xml_id, env_file_path, os_group=None
    ):
        """
        API for other modules to request a bearer token/API key for their daemon.
        This registers the daemon for automated 60-day rotations and provisions synchronously.

        `os_group` (optional): the hamsd_<family> OS group the daemon's account belongs to, so
        its key file is written 0640 with that group instead of 0600 (see the os_group field).
        None leaves an existing registry's group unchanged; an empty string clears it. Only a
        Daemon Key Manager, an administrator or the superuser (a module's post_init_hook) may
        set or clear it: a service account registering itself may not
        widen who can read its own key file.
        """
        # # Tested by [@ANCHOR: COMM_test_register_daemon_api]

        # # Verified by [@ANCHOR: COMM_test_register_daemon_api]

        # # Verified by [@ANCHOR: COMM_test_daemon_key_manager_tour]

        # [@ANCHOR: COMM_register_daemon_api]

        caller = self.env.user

        # Elevate to the internal service account to perform registration
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "daemon_key_manager.user_daemon_key_manager_service"
        )
        self = self.with_user(svc_uid)

        # Refactored: with_user and explicit ACLs remove the need for sudo.
        if "." in user_xml_id:
            daemon_svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                user_xml_id
            )
            user = self.env["res.users"].browse(daemon_svc_uid)
        else:
            # Look up by login. Service account permissions allow cross-company read via ACL.
            user = self.env["res.users"].search([("login", "=", user_xml_id)], limit=1)
            if not user:
                msg = _("Service account with login '%s' not found.")
                raise UserError(msg % user_xml_id)

        # Authorization Check: register_daemon is a privileged API
        # Any service account can register its own daemon, or a Manager can register any daemon.
        if not caller.has_group("daemon_key_manager.group_daemon_key_manager"):
            if not caller.is_service_account:
                if not caller._is_admin() and not caller._is_superuser():
                    msg = _("Unauthorized attempt to register daemon: %s")
                    raise AccessError(msg % daemon_name)
            elif caller.id != user.id:
                msg = _("Service accounts can only provision keys for themselves.")
                raise AccessError(msg)

        may_set_group = (
            caller.has_group("daemon_key_manager.group_daemon_key_manager")
            or caller._is_admin()
            or caller._is_superuser()
        )
        if os_group is not None and not may_set_group:
            # [@ANCHOR: COMM_register_daemon_os_group_manager_only]
            msg = _("Only Daemon Key Managers can set a key file's OS group.")
            raise AccessError(msg)

        # [@ANCHOR: COMM_register_daemon_logic]
        # Multi-company awareness: search for existing daemon name.
        registry = self.env["daemon.key.registry"].with_company(user.company_id.id).search(
            [("name", "=", daemon_name), ("company_id", "=", user.company_id.id)],
            limit=1,
        )
        values = {
            "user_id": user.id,
            "env_file_path": env_file_path,
            "company_id": user.company_id.id,
        }
        if os_group is not None:
            values["os_group"] = os_group
        if not registry:
            values["name"] = daemon_name
            try:
                with self.env.cr.savepoint():
                    registry = self.env["daemon.key.registry"].with_company(user.company_id.id).create(values)
            except IntegrityError as exc:
                if "name_company_uniq" not in (exc.diag.constraint_name or ""):
                    raise
                # A simultaneous first register of this name made the row first. Its commit is invisible to this
                # REPEATABLE READ snapshot, so searching again finds nothing: ask Odoo to run the request again.
                raise ConcurrencyError("the daemon was registered by a simultaneous request") from exc
        else:
            # [@ANCHOR: COMM_register_daemon_idempotency]
            if registry.user_id != user and not may_set_group:
                # [@ANCHOR: COMM_register_daemon_row_bound_to_identity]
                # The row belongs to the identity it was registered for; another service account may not take it over by name.
                msg = _("The daemon '%s' is registered to another account.")
                raise AccessError(msg % daemon_name)
            registry.with_company(user.company_id.id).write(values)
            
        # Flush all pending database changes to trigger @api.constrains now.
        # This prevents a rollback bypass where file I/O occurs before constraints fail.
        self.env.flush_all()

        # _rotate_key_and_write_file() below already calls _ensure_usage_group() itself, after
        # its own active-account/__system__/group_system safety checks -- an earlier version of
        # this method called it directly here too, before those checks run for this call path.
        # Harmless today (nothing commits the transaction in between, so a raised UserError rolls
        # back the raw-SQL group grant along with everything else), but redundant, and a future
        # refactor that adds an intermediate commit could silently turn this into a real
        # privilege-grant-survives-rejection gap. Rely on the single, correctly-ordered call
        # inside _rotate_key_and_write_file() instead.
        if registry.remote_self_rotation:
            # A remote self-rotating daemon holds its own key; registering it again (a module
            # reinstall) must not revoke that key, and the row has just been updated above.
            return True
        registry._rotate_key_and_write_file()
        return True

    @api.private
    @api.model
    def unregister_daemon(self, daemon_name):
        """
        API for a module that stops using a daemon key: removes the registry row named
        `daemon_name` and revokes the API keys it minted for its service account. Returns the
        number of registry rows removed (0 when there is none, so a migration may run it again).
        The service account and the key file on disk stay; the file is not this registry's to
        delete once the row is gone, and an operator removes it.
        """
        # [@ANCHOR: daemon_key_manager:unregister_daemon]
        # Verified by [@ANCHOR: daemon_key_manager:test_unregister_daemon]
        caller = self.env.user
        may_unregister = (
            caller.has_group("daemon_key_manager.group_daemon_key_manager")
            or caller._is_admin()
            or caller._is_superuser()
        )
        if not may_unregister:
            msg = _("Only Daemon Key Managers can unregister a daemon.")
            raise AccessError(msg)

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "daemon_key_manager.user_daemon_key_manager_service"
        )
        manager = self.with_user(svc_uid)
        registries = manager.search([("name", "=", daemon_name)])
        if not registries:
            return 0
        count = len(registries)
        registries.unlink()
        _logger.info("Unregistered daemon %s and revoked its API key.", daemon_name)
        return count

    def write(self, vals):
        """Renaming a row renames its API keys, which rotation, unregister and deletion find by `<name>_key`."""
        # [@ANCHOR: daemon_key_manager:registry_rename_keeps_keys]
        new_names = {}
        if "name" in vals:
            new_names = {
                (r.user_id.id, f"{r.name}_key"): f"{vals['name']}_key" for r in self if r.name != vals["name"]
            }
        result = super().write(vals)
        if new_names:
            keys = self.env["res.users.apikeys"].search(
                [
                    ("user_id", "in", [uid for uid, _name in new_names]),
                    ("name", "in", [name for _uid, name in new_names]),
                ]
            )
            for key in keys:
                new_name = new_names.get((key.user_id.id, key.name))
                if new_name:
                    key.name = new_name
        return result

    def unlink(self):
        """Deleting a registry row revokes the API keys it minted (the same `<name>_key` keys of its account).

        Without this a row deleted from the list or form view left its key valid until it expired, with no
        registry row left to rotate or revoke it."""
        # [@ANCHOR: daemon_key_manager:registry_unlink_revokes_keys]
        # Verified by [@ANCHOR: daemon_key_manager:test_unregister_daemon]
        wanted = {(registry.user_id.id, f"{registry.name}_key") for registry in self}
        revoked = self.env["res.users.apikeys"].search(
            [("user_id", "in", [uid for uid, _name in wanted]), ("name", "in", [name for _uid, name in wanted])]
        ).filtered(lambda key: (key.user_id.id, key.name) in wanted)
        revoked.unlink()
        return super().unlink()

    @api.constrains("key_lifetime_days", "remote_self_rotation")
    # [@ANCHOR: daemon_key_manager:check_key_lifetime_days]
    def _check_key_lifetime_days(self):
        for registry in self:
            days = registry.key_lifetime_days
            if not days:
                continue
            if not registry.remote_self_rotation:
                raise ValidationError(
                    _("Key Lifetime can only be set on a Remote Self-Rotation registry.")
                )
            if not KEY_LIFETIME_DAYS <= days <= MAX_KEY_LIFETIME_DAYS:
                raise ValidationError(
                    _("Key Lifetime must be 0 (the default) or between %(low)d and %(high)d days.")
                    % {"low": KEY_LIFETIME_DAYS, "high": MAX_KEY_LIFETIME_DAYS}
                )

    # [@ANCHOR: daemon_key_manager:lifetime_days]
    def _lifetime_days(self):
        """Days a key minted for this registry lives."""
        self.ensure_one()
        return self.key_lifetime_days or KEY_LIFETIME_DAYS

    # [@ANCHOR: daemon_key_manager:rotation_age_days]
    def _rotation_age_days(self):
        """Days after which a remote daemon's key is due for rotation: 31 days before it expires."""
        self.ensure_one()
        return self._lifetime_days() - (KEY_LIFETIME_DAYS - ROTATION_AGE_DAYS)

    @public_rpc
    def action_apply_key_lifetime(self):
        """
        Extends the key a remote self-rotating daemon holds today to this row's Key Lifetime,
        counted from now, and grants the account the long-lived group that allows it. Never
        shortens a key, and touches nothing when the row uses the default lifetime. The
        daemon needs nothing: its key string does not change, only its expiry.
        """
        # [@ANCHOR: COMM_action_apply_key_lifetime]
        is_su = self.env.is_superuser()
        if not is_su and not self.env.user.has_group("daemon_key_manager.group_daemon_key_manager"):
            raise AccessError(_("Only Daemon Key Managers can change a key's lifetime."))
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "daemon_key_manager.user_daemon_key_manager_service"
        )
        extended = 0
        for registry in self.with_user(svc_uid):
            if not registry.remote_self_rotation or not registry.key_lifetime_days:
                continue
            registry._assert_account_may_hold_key()
            registry._ensure_usage_group(registry.user_id)
            expires = fields.Datetime.now() + datetime.timedelta(days=registry._lifetime_days())
            self.env.cr.execute(
                "UPDATE res_users_apikeys SET expiration_date = %s"
                " WHERE user_id = %s AND name = %s"
                " AND expiration_date IS NOT NULL AND expiration_date < %s"
                " AND expiration_date >= now() at time zone 'utc'",
                (expires, registry.user_id.id, f"{registry.name}_key", expires),
            )
            extended += self.env.cr.rowcount
            _logger.warning(
                "Key lifetime applied for daemon %s (account %s): %d active key(s) now expire in %d days.",
                registry.name,
                registry.user_id.login,
                self.env.cr.rowcount,
                registry._lifetime_days(),
            )
        return extended

    # [@ANCHOR: daemon_key_manager:ensure_usage_group]
    def _ensure_usage_group(self, user):
        """
        Grants `group_daemon_key_usage` (the 90-day API-key-duration group) to `user`
        if it doesn't already have it.

        Without this, a daemon (`backup_worker`, say) fails to rotate its own key with
        `ValidationError: You cannot exceed 1.0 days` from
        `res.users._check_expiration_date()`, despite this exact group having been
        granted once already: every daemon service account this
        codebase defines declares its OWN `group_ids` as a static `(6, 0, [...])` eval
        in a `noupdate="0"` XML record -- intentionally, so upgrading a daemon module
        can revoke a group it no longer wants the account to hold (see
        `backup_management/security/security.xml`'s own comment on exactly
        this mechanism). But `group_daemon_key_usage` was never one of the groups any
        of those per-module `(6, 0, [...])` lists statically declared -- it was only
        ever granted dynamically, here, via the raw-SQL insert below, the first time
        `register_daemon()` ran for that account. A `(6, 0, [...])` eval *replaces* the
        full group set, so the next ordinary module upgrade after that first
        registration silently wipes this dynamically-granted membership back out
        again, with no error anywhere -- no `is_service_account`
        XML record in this codebase statically includes this
        group. `register_daemon()` alone re-granting it doesn't help, since `register_daemon()` isn't what runs on a later,
        ordinary key rotation -- `action_rotate_key()` and the nightly
        `cron_rotate_all_keys()` are, and neither of them re-checks it. Calling this
        from `_rotate_key_and_write_file()` itself (this method's own real caller,
        reached by all three of `register_daemon()`, `action_rotate_key()`, and the
        cron) makes every rotation path self-healing regardless of what an
        intervening module upgrade did to `group_ids`, without editing every
        individual daemon module's own security.xml (which would only fix today's
        known daemons, not tomorrow's).
        """
        groups = [
            self.env.ref("daemon_key_manager.group_daemon_key_usage", raise_if_not_found=False)
        ]
        if self and self._lifetime_days() > KEY_LIFETIME_DAYS:
            # A longer-lived key needs a group whose api_key_duration allows it (security.xml).
            groups.append(
                self.env.ref(
                    "daemon_key_manager.group_daemon_key_usage_long", raise_if_not_found=False
                )
            )
        for usage_group in groups:
            self._grant_usage_group(user, usage_group)

    def _grant_usage_group(self, user, usage_group):
        """Puts `user` in `usage_group` by direct insert (see _ensure_usage_group)."""
        if usage_group and usage_group not in user.group_ids:
            # Mechanical bypass of ORM ACLs via raw SQL to adhere to the ZERO-SUDO mandate.
            # Directly assigning to group_ids via .write() requires base.group_erp_manager.
            # We insert directly into the relationship table as our service account is
            # the authority for daemon key management.
            # [@ANCHOR: COMM_privilege_escalation_bypass]
            q = (
                "INSERT INTO res_groups_users_rel (uid, gid) "
                "VALUES (%s, %s) ON CONFLICT DO NOTHING"
            )
            self.env.cr.execute(q, (user.id, usage_group.id))
            user.invalidate_recordset()
            self.env.registry.clear_cache()

    @public_rpc
    def action_force_provision_all(self, *args, **kwargs):
        # # Tested by [@ANCHOR: COMM_test_force_provisioning]

        # [@ANCHOR: COMM_action_force_provision_all_api]

        # # Verified by [@ANCHOR: COMM_test_unauthorized_access]
        """
        Synchronously provisions API keys for all registered daemons.
        Designed to be called via `odoo-bin shell` during systemd bootstrapping
        to prevent race conditions before daemon startup.
        """
        # Ensure only authorized users can call this
        is_su = self.env.is_superuser()
        has_grp = self.env.user.has_group(
            "daemon_key_manager.group_daemon_key_manager"
        )
        if not is_su and not has_grp:
            msg = _("Only Daemon Key Managers can provision keys.")
            raise AccessError(msg)

        # Elevate to the internal service account
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "daemon_key_manager.user_daemon_key_manager_service"
        )
        self = self.with_user(svc_uid)

        # [@ANCHOR: COMM_force_provision_logic]
        # A remote self-rotating registry is left alone: re-provisioning it here
        # would revoke the key the remote daemon holds (see
        # COMM_remote_self_rotation_excluded_from_local_rotation). This runs on
        # every hams.daemon.keys.service start, so it is not a rare path.
        # Verified by [@ANCHOR: COMM_test_force_provisioning_partial_failure]
        registries = self.env["daemon.key.registry"].search(
            [("remote_self_rotation", "=", False)], limit=1000
        )
        # [@ANCHOR: COMM_force_provision_skips_archived]
        # A row whose service account is archived belongs to a daemon that was removed (the wildcard certificate
        # renewal, for one). It is not a failure: skip it, say so once, and keep the unit green so a real failure
        # is not hidden. Verified by [@ANCHOR: COMM_test_force_provision_skips_archived]
        skipped = registries.filtered(lambda r: not r.user_id.active)
        if skipped:
            _logger.info(
                "Skipping key provisioning for %d daemon(s) whose service account is archived: %s",
                len(skipped), ", ".join(skipped.mapped("name")),
            )
            registries = registries - skipped
        user_ids = registries.mapped("user_id").ids
        key_names = [f"{reg.name}_key" for reg in registries]
        pre_fetched_keys = self.env["res.users.apikeys"].search([
            ("user_id", "in", user_ids),
            ("name", "in", key_names)
        ], limit=1000)
        # Real fix, found by an adversarial security review: this used to
        # re-raise (UserError/ValidationError/AccessError) or convert-and-
        # raise (OSError) on the FIRST failing registry, aborting the
        # whole bootstrap batch -- directly contradicting this module's
        # own documented "Graceful Failure... one failed file-write does
        # not block other rotations" contract (true only for the cron
        # path, `_cron_rotate_all_keys` above, before this fix). Since
        # this runs during systemd bootstrap "to prevent race conditions
        # before daemon startup," aborting on daemon #1's broken key file
        # meant daemons #2 through #N never got provisioned either, even
        # though nothing was actually wrong with their own registries.
        # Every registry is now attempted regardless of an earlier
        # failure; failures are collected and reported together at the
        # end via the same UserError-raising convention this function
        # already used, so a caller (systemd bootstrap script, or a human
        # via `odoo-bin shell`) still learns something went wrong, but
        # everything that COULD succeed still does.
        failures = []
        for reg in registries:
            _logger.info("Synchronously provisioning key for daemon: %s", reg.name)
            try:
                # A savepoint per daemon: a failure part-way through one registry undoes that registry's own
                # database changes (the old key is restored) without touching the daemons that already succeeded.
                with self.env.cr.savepoint():
                    reg.with_company(reg.company_id.id)._rotate_key_and_write_file(pre_fetched_keys=pre_fetched_keys)
            except Exception as e:  # audit-ignore-catch-all: every registry is attempted, whatever one of them raises
                _logger.exception("Failed to provision key for daemon %s: %s", reg.name, e)
                failures.append(reg.name)

        if failures:
            # Return, do not raise. Raising here would roll back the whole transaction, including the rotations
            # that had succeeded -- but their new keys were already written to their key files, so the files and the
            # database would disagree and those daemons would be refused (one unrelated daemon's failure
            # would leave the others unauthorised until the next successful run). A failure is
            # reported in the result instead, and the caller commits what succeeded. The systemd bootstrap script
            # turns a non-success result into a failed unit.
            msg = _(
                "Provisioned keys for %(ok)d daemon(s); FAILED for: %(failed)s. "
                "Check the server log for each failure's own real error."
            )
            return {
                "type": "ir.actions.client",
                "tag": "display_notification",
                "params": {
                    "title": _("Some keys were not provisioned"),
                    "message": msg % {"ok": len(registries) - len(failures), "failed": ", ".join(failures)},
                    "sticky": True,
                    "type": "danger",
                },
            }

        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Success"),
                "message": _("All keys provisioned successfully."),
                "sticky": False,
                "type": "success",
            },
        }

    @public_rpc
    def action_rotate_key(self):
        """
        Manually rotate the key for a single daemon.
        """
        # [@ANCHOR: COMM_action_rotate_key_api]

        # # Verified by [@ANCHOR: COMM_test_action_rotate_key]
        self.ensure_one()

        has_grp = self.env.user.has_group(
            "daemon_key_manager.group_daemon_key_manager"
        )
        if not has_grp:
            msg = _("Only Daemon Key Managers can rotate keys.")
            raise AccessError(msg)

        self.with_company(self.company_id.id)._rotate_key_and_write_file()

        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Success"),
                "message": _("Key for '%s' rotated successfully.") % self.name,
                "sticky": False,
                "type": "success",
                "next": {"type": "ir.actions.client", "tag": "reload"},
            },
        }

    @public_rpc
    @api.model
    def rotate_own_key(self, daemon_name, current_key):
        """
        Remote self-rotation, called over JSON-2 by a daemon that runs on another
        machine (Remote Self-Rotation set on its registry), authenticated with its
        current key. Odoo cannot write that machine's key file, so the daemon
        fetches its new key itself, in two calls, and no key is revoked until the
        daemon has proved it holds the new one:

        1. Called with the registry's active key. When the key is older than
           ROTATION_AGE_DAYS, a new key is minted and returned and the active key
           is left valid. Otherwise nothing changes.
           Returns {"status": "issued", "login": ..., "key": ...} or
           {"status": "not_due", "next_rotation": ...}.
        2. The daemon writes the new key to its key file and calls again with it.
           The old key is revoked, the new key becomes the active one, it is
           written to env_file_path on this machine as well, and last_rotated is
           set. Returns {"status": "confirmed"}.

        A lost response at any point leaves the daemon holding a valid key: a lost
        step-1 reply means the daemon still has the old key, and its next step 1
        replaces the unused new key; a lost step-2 reply means the daemon has the
        new key on disk, and its next call (with that key) completes step 2.

        `current_key` must be a valid key of this registry (not merely any key of
        the same service account), so another daemon sharing the account cannot
        rotate this registry. Rotation is only ever issued once the key is due,
        which bounds how often a stolen key could renew itself, and every issue and
        confirmation is logged at WARNING.
        """
        # [@ANCHOR: COMM_rotate_own_key_api]

        # # Verified by [@ANCHOR: COMM_test_rotate_own_key_two_phase]
        caller = self.env.user
        refused = _("Remote self-rotation is not available for daemon '%s'.")
        if not isinstance(daemon_name, str) or not isinstance(current_key, str):
            raise AccessError(refused % daemon_name)
        if len(current_key) <= INDEX_SIZE:
            raise AccessError(refused % daemon_name)

        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "daemon_key_manager.user_daemon_key_manager_service"
        )
        registry_model = (
            self.with_user(svc_uid)
            .with_company(caller.company_id.id)
            .env["daemon.key.registry"]
        )
        registry = registry_model.search(
            [
                ("name", "=", daemon_name),
                ("user_id", "=", caller.id),
                ("remote_self_rotation", "=", True),
            ],
            limit=1,
        )
        # One message for "no such registry", "not yours" and "not remote", so
        # the refusal does not reveal which registries exist.
        if not registry:
            raise AccessError(refused % daemon_name)
        registry._assert_account_may_hold_key()

        presented_key_id = registry._own_key_row_id(current_key)
        if not presented_key_id:
            raise AccessError(refused % daemon_name)

        if presented_key_id == registry.pending_key_id:
            return registry._confirm_remote_rotation(current_key)
        return registry._issue_remote_rotation()

    # [@ANCHOR: daemon_key_manager:own_key_row_id]
    def _own_key_row_id(self, raw_key):
        """
        Id of the live res.users.apikeys row of this registry that `raw_key` is, or
        None. The key's hash and index are not ORM fields, so they are read with SQL.
        """
        self.ensure_one()
        self.env.cr.execute(
            "SELECT id, key FROM res_users_apikeys"
            " WHERE user_id = %s AND name = %s AND index = %s"
            " AND (expiration_date IS NULL"
            " OR expiration_date >= now() at time zone 'utc')",
            (self.user_id.id, f"{self.name}_key", raw_key[:INDEX_SIZE]),
        )
        for row_id, hashed in self.env.cr.fetchall():
            if KEY_CRYPT_CONTEXT.verify(raw_key, hashed):
                return row_id
        return None

    def _issue_remote_rotation(self):
        """Step 1 of rotate_own_key(): mint the new key, revoke nothing yet."""
        self.ensure_one()
        # [@ANCHOR: COMM_rotate_own_key_issue]
        if self.last_rotated:
            age = datetime.timedelta(days=self._rotation_age_days())
            due_at = self.last_rotated + age
            if fields.Datetime.now() < due_at:
                return {
                    "status": "not_due",
                    "next_rotation": fields.Datetime.to_string(due_at),
                }

        apikeys = self.env["res.users.apikeys"]
        if self.pending_key_id:
            # An earlier step 1 whose reply never reached the daemon (or whose
            # key it never confirmed): that key is unused, so replace it.
            stale = apikeys.search([("id", "=", self.pending_key_id)], limit=1)
            stale.unlink()

        self._ensure_usage_group(self.user_id)
        raw_key = self._mint_key(f"{self.name}_key")
        self.pending_key_id = self._own_key_row_id(raw_key)
        _logger.warning(
            "Remote self-rotation: issued a new key for daemon %s (account %s); "
            "the old key stays valid until the daemon confirms the new one.",
            self.name,
            self.user_id.login,
        )
        return {"status": "issued", "login": self.user_id.login, "key": raw_key}

    def _confirm_remote_rotation(self, new_key):
        """Step 2 of rotate_own_key(): the daemon holds the new key; revoke the rest."""
        self.ensure_one()
        # [@ANCHOR: COMM_rotate_own_key_confirm]
        superseded = self.env["res.users.apikeys"].search(
            [
                ("user_id", "=", self.user_id.id),
                ("name", "=", f"{self.name}_key"),
                ("id", "!=", self.pending_key_id),
            ],
            limit=100,
        )
        superseded.unlink()
        # Keep this machine's copy current too, so env_file_path always holds the
        # live key (it is where an operator re-copies the key from if the remote
        # machine loses its file).
        self._write_secure_env_file(
            self.env_file_path,
            self.user_id.login,
            new_key,
            group=self.os_group or None,
        )
        self.pending_key_id = 0
        self.last_rotated = fields.Datetime.now()
        _logger.warning(
            "Remote self-rotation: daemon %s (account %s) confirmed its new key; "
            "%d old key(s) revoked.",
            self.name,
            self.user_id.login,
            len(superseded),
        )
        return {"status": "confirmed"}

    def _rotate_key_and_write_file(self, pre_fetched_keys=None):
        # # Tested by [@ANCHOR: COMM_test_force_provisioning]

        # # Verified by [@ANCHOR: COMM_test_unauthorized_access]
        self.ensure_one()

        has_grp = self.env.user.has_group(
            "daemon_key_manager.group_daemon_key_manager"
        )
        if not has_grp:
            msg = _("Only Daemon Key Managers can rotate keys.")
            raise AccessError(msg)

        if self.remote_self_rotation:
            # [@ANCHOR: COMM_remote_self_rotation_excluded_from_local_rotation]
            # This path revokes the old key and writes the new one to a file on
            # THIS machine. For a daemon on another machine that strands it on
            # a revoked key: it cannot see the file. It rotates through
            # rotate_own_key() instead.
            msg = _(
                "Daemon '%s' rotates its own key remotely (Remote Self-Rotation). "
                "Rotating it here would revoke the key the remote daemon holds. "
                "Clear Remote Self-Rotation first if you really mean to."
            )
            raise UserError(msg % self.name)

        self._assert_account_may_hold_key()

        # Self-healing re-grant: see _ensure_usage_group()'s own docstring for why this
        # can't be assumed to still hold just because register_daemon() granted it once.
        self._ensure_usage_group(self.user_id)

        key_name = f"{self.name}_key"

        # Revoke old keys for this specific service account AND daemon
        # # Tested by [@ANCHOR: COMM_test_cron_rotate_all_keys]

        # [@ANCHOR: COMM_revoke_old_keys_logic]

        # # Tested by [@ANCHOR: COMM_test_key_ownership]
        # Note: res.users.apikeys access is granted via ir.model.access.csv for our group.
        # We search and unlink keys belonging to the target service account.
        if pre_fetched_keys is not None:
            # exists() first: the batch callers fetch every registry's keys once, and an
            # earlier registry in the same run has already unlinked its own. Reading a
            # field on those deleted records raises MissingError, which would fail every
            # registry after the first one that actually revoked something.
            old_keys = pre_fetched_keys.exists().filtered(
                lambda k: k.user_id.id == self.user_id.id and k.name == key_name
            )
        else:
            old_keys = self.env["res.users.apikeys"].search(
                [("user_id", "=", self.user_id.id), ("name", "=", key_name)], limit=100
            )
        if old_keys:
            old_keys.unlink()

        # Generate new key
        # # Tested by [@ANCHOR: COMM_test_cron_rotate_all_keys]

        # [@ANCHOR: COMM_generate_new_key_logic]

        # # Tested by [@ANCHOR: COMM_test_key_ownership]

        # # Verified by [@ANCHOR: COMM_test_key_ownership]
        raw_key = self._mint_key(key_name)

        # Write to secure file
        self._write_secure_env_file(
            self.env_file_path,
            self.user_id.login,
            raw_key,
            group=self.os_group or None,
        )
        self.last_rotated = fields.Datetime.now()
        _logger.info(
            "Successfully rotated and exported API key for daemon: %s", self.name
        )

    # [@ANCHOR: daemon_key_manager:mint_key]
    def _mint_key(self, key_name):
        """Generates a key named `key_name` for this registry's account, living `_lifetime_days()` days."""
        self.ensure_one()
        expiration_date = fields.Datetime.now() + datetime.timedelta(days=self._lifetime_days())

        # Odoo enforces a strict expiration limit on API keys based on the user's groups.
        # We execute as the target service account. The required duration (90 days)
        # is granted by the 'group_daemon_key_usage' group assigned in register_daemon.
        return (
            self.env["res.users.apikeys"]
            .with_user(self.user_id.id)
            ._generate("rpc", key_name, expiration_date)
        )

    def _assert_account_may_hold_key(self):
        """Refuses archived accounts and __system__/group_system/group_erp_manager accounts (the same two groups
        zero_sudo_verify_service_uid refuses)."""
        self.ensure_one()
        if not self.user_id.active:
            # [@ANCHOR: COMM_rotation_safety_archived_user]

            # # Verified by [@ANCHOR: COMM_test_rotation_safety_archived_user]
            msg = _("Cannot rotate key for archived service account: %s")
            raise UserError(msg % self.user_id.login)

        if (
            self.user_id.id == self.env.ref("base.user_root").id
            or self.user_id._has_group("base.group_system")
            or self.user_id._has_group("base.group_erp_manager")
        ):
            msg = _(
                "Security Alert: The __system__ user ID cannot be used "
                "to provision a key. This account is forbidden from "
                "RPC calls."
            )
            raise UserError(msg)

    @api.model
    def _resolve_os_group(self, group):
        """Returns the gid of the hamsd_<family> OS group `group`, or raises UserError.

        A name that does not match OS_GROUP_RE and a group the host does not have are both
        refused: a key file is never silently written with another group, or with the Odoo
        user's own, because provisioning has not run yet.
        """
        # [@ANCHOR: COMM_resolve_os_group]
        if not OS_GROUP_RE.match(group or ""):
            msg = _("The OS group must be named hamsd_<family>. Got: %s")
            raise UserError(msg % group)
        try:
            return grp.getgrnam(group).gr_gid
        except KeyError:  # burn-ignore-os-account-probe
            msg = _(
                "The OS group %s does not exist on this host. Run the provisioning "
                "(provision.py) that creates the daemon account, then retry."
            )
            raise UserError(msg % group)

    def _write_secure_env_file(self, path, login, key, group=None):
        """
        Writes the credentials to the specified path and locks permissions to 0600, or, when
        `group` names a hamsd_<family> OS group, to 0640 with that group so the one daemon
        account in it can read the file. Creates directories with 0700 if they do not exist;
        the key root directory itself is kept at 0710 (owner full, group traverse only). A
        group file must be in that family's own key directory (key_directory_for_group()), which
        is kept owned by the writer with that group at 0750: the group can traverse and read it,
        nobody else can enter, the writer writes.
        """
        # # Tested by [@ANCHOR: COMM_test_register_daemon_api]

        # [@ANCHOR: COMM_write_secure_env_file_logic]
        path = os.path.realpath(path)
        mandatory_prefix = "/opt/hams/etc/keys/"
        if not path.startswith(mandatory_prefix):
            msg = _(
                "Security Alert: The environment file path must start "
                "with '%s'. (Resolved path: %s)"
            )
            raise UserError(msg % (mandatory_prefix, path))

        try:
            directory = os.path.normpath(os.path.dirname(path))
            # [@ANCHOR: COMM_key_root_directory_mode]
            directory_mode = (
                KEY_ROOT_DIR_MODE if directory == KEY_ROOT_DIR else KEY_SUBDIR_MODE
            )
            gid = self._resolve_os_group(group) if group else None
            if gid is not None:
                # [@ANCHOR: COMM_write_secure_env_file_group_directory]
                # Verified by [@ANCHOR: COMM_test_family_key_directory]
                # A group file never goes in the shared key root or another family's directory.
                expected = key_directory_for_group(group)
                if directory != expected:
                    msg = _(
                        "A key file for the OS group %(group)s must be in its own key "
                        "directory %(expected)s, not in %(actual)s."
                    )
                    raise UserError(
                        msg % {"group": group, "expected": expected, "actual": directory}
                    )
            if not os.path.exists(directory):
                # Sandbox the creation: ensure we don't escape via symlinks
                os.makedirs(directory, mode=directory_mode, exist_ok=True)
            if gid is not None:
                # Group first, readable second, as for the file below: the directory is 0700
                # until its group is the family's, so it is never group-readable under another
                # group. An unprivileged process may only chgrp a directory it owns to a group
                # it is a member of (provisioning adds the Odoo user to the family group).
                try:
                    os.chown(directory, -1, gid)
                except PermissionError:
                    msg = _(
                        "The Odoo server user cannot hand the key directory %(directory)s to the "
                        "OS group %(group)s (it is not a member of the group, or does not own the "
                        "directory). Provisioning adds it to the group and creates the directory; "
                        "restart odoo.service and hams.daemon.keys.service afterwards."
                    )
                    raise UserError(msg % {"directory": directory, "group": group})
                directory_mode = KEY_GROUP_DIR_MODE
            # Ensure the directory has the correct permissions
            try:
                os.chmod(directory, directory_mode)
            except PermissionError:
                msg = _(
                    "Security Alert: Could not enforce secure "
                    "permissions on %s."
                )
                raise UserError(msg % directory)

            # Real, CRITICAL fix, found by an adversarial security
            # review, live-reproduced on this exact dev box: the old code
            # opened `path` directly with O_CREAT|O_TRUNC. O_CREAT is a
            # no-op when `path` already exists (e.g. left behind by an
            # earlier run under a different OS user/ownership) -- open()
            # still SUCCEEDS as long as the EXISTING file's own
            # permissions happen to allow this process to write it (a
            # real, observed case here: three files left world-writable
            # by an earlier partial run), with only the later fchmod()
            # failing (this process isn't the file's owner, so it can't
            # change its mode) -- and that failure used to just be logged
            # as a warning while a fresh, currently-VALID credential got
            # written into the still-insecurely-permissioned file anyway.
            # Confirmed live: every ~59-day rotation cycle re-armed a
            # real exposure this way. Worse, O_TRUNC destroys whatever
            # was at `path` immediately on open, BEFORE any permission
            # problem could even be detected -- so merely refusing to
            # proceed at the fchmod step (an earlier version of this fix)
            # would still have destroyed the prior, possibly-still-valid
            # credential on every failed attempt.
            #
            # Real fix: write to a brand-new temp file in the same
            # directory (always correctly owned and 0600 from creation --
            # this process made it, no race, no dependency on whatever
            # existed at `path` before) and atomically `os.rename()` it
            # onto the real target. os.rename() only requires write
            # permission on the DIRECTORY (already confirmed above via
            # the chmod/makedirs check), never any permission on the file
            # being replaced -- so this now correctly and atomically
            # secures the file on every call regardless of what existed
            # there before, rather than merely detecting and refusing a
            # bad prior state.
            fd, tmp_path = tempfile.mkstemp(dir=directory, prefix=".daemon_key_")
            try:
                try:
                    os.fchmod(fd, 0o600)
                    if gid is not None:
                        # [@ANCHOR: COMM_write_secure_env_file_group]
                        # Group first, readable second: the file is 0600 until the group is
                        # the intended one, so it is never group-readable under another
                        # group. An unprivileged process may only chgrp to a group it is a
                        # member of; if the Odoo server was started before provisioning
                        # added it, this raises and the old key file stays untouched.
                        try:
                            os.fchown(fd, -1, gid)
                        except PermissionError:
                            msg = _(
                                "The Odoo server user is not a member of the OS group "
                                "%s, so it cannot hand it the key file. Provisioning "
                                "adds it to the group; restart odoo.service and "
                                "hams.daemon.keys.service afterwards."
                            )
                            raise UserError(msg % group)
                except BaseException:  # audit-ignore-catch-all
                    # Cleanup-then-reraise: must catch every kind of interruption
                    # (including KeyboardInterrupt/SystemExit) to avoid leaking this
                    # fd, and always re-raises unconditionally, so nothing is
                    # silently swallowed.
                    os.close(fd)
                    raise
                with os.fdopen(fd, "w") as env_file:
                    env_file.write("# Auto-generated by daemon.key.registry\n")
                    env_file.write("ODOO_RPC_LOGIN=%s\n" % login)
                    env_file.write("ODOO_RPC_KEY=%s\n" % key)
                    env_file.flush()
                    # On disk before the rename: a power loss must not publish an empty key file.
                    os.fsync(env_file.fileno())
                    if gid is not None:
                        os.fchmod(env_file.fileno(), KEY_FILE_GROUP_MODE)
                os.rename(tmp_path, path)
            except BaseException:  # audit-ignore-catch-all
                # Same cleanup-then-reraise idiom as above, for the temp file itself.
                if os.path.exists(tmp_path):
                    os.remove(tmp_path)
                raise
        except PermissionError as e:
            msg = "Failed to write secure env file %s due to permissions: %s"
            _logger.error(msg, path, e)
            raise
        except OSError as e:
            msg = "OS error writing secure env file %s: %s"
            _logger.error(msg, path, e)
            raise

    # [@ANCHOR: daemon_key_manager:mark_rotation_failed]
    def _mark_rotation_failed(self, reg):
        """Records, in its own committed write, that the cron just failed to rotate `reg`."""
        reg.last_rotation_failed_at = fields.Datetime.now()
        self.env.cr.commit()

    @api.model
    def _cron_rotate_all_keys(self):
        """
        Executes via ir.cron. Rotates keys for all registered daemons.
        Uses stateless batching and programmatic re-triggering.
        """
        # # Tested by [@ANCHOR: COMM_test_cron_rotate_all_keys]

        # [@ANCHOR: COMM_cron_rotation_logic]
        svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
            "daemon_key_manager.user_daemon_key_manager_service"
        )
        self = self.with_user(svc_uid)

        threshold = fields.Datetime.now() - datetime.timedelta(days=ROTATION_AGE_DAYS)
        registries = self.env["daemon.key.registry"].search(
            [
                ("remote_self_rotation", "=", False),
                # An archived service account marks a removed daemon: it can never rotate, and would sort first
                # and fill the batch of 10 forever.
                ("user_id.active", "=", True),
                "|",
                ("last_rotated", "=", False),
                ("last_rotated", "<", threshold),
            ],
            limit=10,
            order="last_rotation_failed_at asc nulls first, last_rotated asc, id",
        )
        user_ids = registries.mapped("user_id").ids
        key_names = [f"{reg.name}_key" for reg in registries]
        pre_fetched_keys = self.env["res.users.apikeys"].search([
            ("user_id", "in", user_ids),
            ("name", "in", key_names)
        ], limit=1000)

        rotated = 0
        for reg in registries:
            reg_name = reg.name
            try:
                reg.with_company(reg.company_id.id)._rotate_key_and_write_file(pre_fetched_keys=pre_fetched_keys)
                reg.last_rotation_failed_at = False
                self.env.cr.commit()
                rotated += 1
            except (OSError, UserError, ValidationError, AccessError) as e:
                # Real, CRITICAL fix, found by an adversarial security
                # review: this used to run
                # `UPDATE daemon_key_registry SET last_rotated = NOW()`
                # even on a FAILED rotation, marking it as if it had
                # succeeded. Since the eligibility query above is
                # `last_rotated < threshold`, that silently exempted a
                # registry whose rotation is demonstrably broken (e.g.
                # the file-permission gap `_write_secure_env_file` now
                # refuses to silently paper over) from any retry for
                # another ~59 days -- directly defeating this module's
                # own documented security property ("the key will expire
                # and be revoked within 60 days... even if a backup is
                # stolen") for exactly the registries most likely to
                # actually need that property enforced. Leaving
                # `last_rotated` untouched keeps this registry eligible, so
                # it is retried on later cycles until it genuinely succeeds;
                # `last_rotation_failed_at` only sorts it AFTER the registries
                # that have not just failed, so ten permanent failures cannot
                # fill the batch of 10 and starve every other registry.
                self.env.cr.rollback()
                self._mark_rotation_failed(reg)
                _logger.error(
                    "Managed failure rotating key for daemon %s: %s", reg_name, e
                )
            except Exception as e:  # audit-ignore-catch-all
                self.env.cr.rollback()
                self._mark_rotation_failed(reg)
                _logger.error(
                    "Unexpected error during key rotation for daemon %s: %s",
                    reg.name,
                    e,
                    exc_info=True,
                )

        # Re-trigger only while a batch made progress: a batch of 10 that all failed would otherwise re-trigger forever.
        if len(registries) == 10 and rotated:
            self.env.ref("daemon_key_manager.ir_cron_rotate_daemon_keys")._trigger()


# [@ANCHOR: daemon_key_manager:apikey_revocation_log]
# Verified by [@ANCHOR: daemon_key_manager:test_apikey_revocation_log]
class ResUsersApikeys(models.Model):
    _inherit = "res.users.apikeys"

    def unlink(self):
        """Every revocation (core _remove, registry rotation, manual) goes through unlink: log first.

        The log row is written in SQL so any revoking user can leave it without any create access
        to the log model (which has none: read-only ACL, unlink/write raise)."""
        # [@ANCHOR: daemon_key_manager:apikey_revocation_log_hook]
        actor = self.env.user
        for key in self:
            owner = key.user_id
            if actor == owner:
                source = "user"
            elif actor.id == 1:
                source = "automatic"
            else:
                source = "admin"
            self.env.cr.execute("SELECT key FROM res_users_apikeys WHERE id = %s", (key.id,))
            stored_hash = self.env.cr.fetchone()[0] or ""
            self.env.cr.execute(
                "INSERT INTO apikey_revocation_log (name, owner_id, owner_login, revoked_by_id,"
                " revoked_by_login, key_name, key_scope, key_id, key_fingerprint, source, revoked_at,"
                " create_uid, create_date, write_uid, write_date)"
                " VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, now() at time zone 'UTC',"
                " %s, now() at time zone 'UTC', %s, now() at time zone 'UTC')",
                (
                    f"{key.name} ({key.id})", owner.id, owner.login, actor.id, actor.login,
                    key.name, key.scope or "", key.id,
                    hashlib.sha256(stored_hash.encode()).hexdigest()[:12], source,
                    actor.id, actor.id,
                ),
            )
        return super().unlink()
