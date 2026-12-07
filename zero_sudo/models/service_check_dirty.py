# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Any ORM write to res.users or res.groups ends the cached service-account check.

`zero_sudo.models.security_utils` caches a passed `zero_sudo_verify_service_uid` per worker process, stamped with the registry cache sequence. The
verdict reads res_users, res_groups_users_rel and res_groups_implied_rel, which only these two models write. Any write,
flush or delete on them marks the transaction dirty (`_get_service_uid` runs the live check from then on), and a change
to a field the verdict reads also calls `registry.clear_cache()`, which Odoo signals to every worker at commit."""
from odoo import models

from .security_utils import mark_service_check_dirty


_VERDICT_FIELDS = {"active", "group_ids", "is_service_account", "user_ids", "implied_ids", "implied_by_ids"}


# [@ANCHOR: zero_sudo:svc_check_dirty_mixin_class]
class _MarksServiceCheckDirty(models.AbstractModel):
    _name = "zero_sudo.service.check.dirty"
    _description = "Marks the service-account check memo dirty on writes"

    def _drop_verdict_cache(self, vals):
        # [@ANCHOR: zero_sudo:svc_drop_verdict_cache]
        mark_service_check_dirty(self.env.cr)
        if _VERDICT_FIELDS.intersection(vals):
            self.env.registry.clear_cache()

    def write(self, vals):
        # [@ANCHOR: zero_sudo:svc_check_dirty_write]
        self._drop_verdict_cache(vals)
        return super().write(vals)

    def _write_multi(self, vals_list):
        # [@ANCHOR: zero_sudo:svc_check_dirty_write_multi]
        for vals in vals_list:
            self._drop_verdict_cache(vals)
        return super()._write_multi(vals_list)

    def unlink(self):
        # [@ANCHOR: zero_sudo:svc_check_dirty_unlink]
        self._drop_verdict_cache(_VERDICT_FIELDS)
        return super().unlink()


# [@ANCHOR: zero_sudo:svc_check_dirty_res_users_class]
class ResUsersServiceCheckDirty(models.Model):
    _name = "res.users"
    _inherit = ["res.users", "zero_sudo.service.check.dirty"]


# [@ANCHOR: zero_sudo:svc_check_dirty_res_groups_class]
class ResGroupsServiceCheckDirty(models.Model):
    _name = "res.groups"
    _inherit = ["res.groups", "zero_sudo.service.check.dirty"]
