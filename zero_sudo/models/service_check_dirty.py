# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Any ORM write to res.users or res.groups ends the per-transaction memo of the service-account check.

`zero_sudo.models.security_utils` memoises a passed `zero_sudo_verify_service_uid` per transaction. The verdict reads
res_users, res_groups_users_rel and res_groups_implied_rel, which only these two models write, so any write, flush
or delete on them marks the transaction dirty and `_get_service_uid` runs the live check from then on."""
from odoo import models

from .security_utils import mark_service_check_dirty


# [@ANCHOR: zero_sudo:svc_check_dirty_mixin_class]
class _MarksServiceCheckDirty(models.AbstractModel):
    _name = "zero_sudo.service.check.dirty"
    _description = "Marks the service-account check memo dirty on writes"

    def write(self, vals):
        # [@ANCHOR: zero_sudo:svc_check_dirty_write]
        mark_service_check_dirty(self.env.cr)
        return super().write(vals)

    def _write_multi(self, vals_list):
        # [@ANCHOR: zero_sudo:svc_check_dirty_write_multi]
        mark_service_check_dirty(self.env.cr)
        return super()._write_multi(vals_list)

    def unlink(self):
        # [@ANCHOR: zero_sudo:svc_check_dirty_unlink]
        mark_service_check_dirty(self.env.cr)
        return super().unlink()


# [@ANCHOR: zero_sudo:svc_check_dirty_res_users_class]
class ResUsersServiceCheckDirty(models.Model):
    _name = "res.users"
    _inherit = ["res.users", "zero_sudo.service.check.dirty"]


# [@ANCHOR: zero_sudo:svc_check_dirty_res_groups_class]
class ResGroupsServiceCheckDirty(models.Model):
    _name = "res.groups"
    _inherit = ["res.groups", "zero_sudo.service.check.dirty"]
