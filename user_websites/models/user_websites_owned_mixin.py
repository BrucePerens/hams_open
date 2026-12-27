# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. Licensed under the GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later).
import logging
from odoo import models, fields, api, _
from odoo.exceptions import AccessError, ValidationError

_logger = logging.getLogger(__name__)


# [@ANCHOR: user_websites_user_websites_owned_mixin_user_websites_owned_mixin]
class UserWebsitesOwnedMixin(models.AbstractModel):
    """
    An abstract mixin that provides the 'Proxy Ownership' pattern to any model.
    Inherit this to securely tie a model to a user or a group website.
    """

    _name = "user_websites.owned.mixin"
    _description = "User Websites Proxy Ownership Mixin"
    name = fields.Char(string="Name", default=lambda self: self._description)

    owner_user_id = fields.Many2one(
        "res.users",
        string="Owner",
        index=True,
        ondelete="cascade",
        help="The user who 'owns' this record business-wise.",
    )

    user_websites_group_id = fields.Many2one(
        "user.websites.group",
        string="Group Owner",
        help="The group that owns this record.",
        ondelete="cascade",
        index=True,
    )

    # [@ANCHOR: user_websites:field_hidden_by_eligibility]
    hidden_by_eligibility = fields.Boolean(
        string="Hidden While Ineligible",
        default=False,
        copy=False,
        index=True,
        help="Unpublished by res.users.reconcile_website_eligibility() because the owner may not have a "
        "site right now; republished when they may again. Never set on a piece the owner unpublished "
        "themselves.",
    )

    # [@ANCHOR: user_websites:field_deleted_by_owner]
    deleted_by_owner = fields.Datetime(
        string="Deleted By Owner",
        copy=False,
        index=True,
        help="When the owner pressed Delete. The record is kept, archived, and hidden from every public "
        "surface and from the owner's lists; the owner can restore it. The platform retains data, so "
        "this is a removal from view, never an erasure.",
    )

    def _user_site_slugs(self):
        """{record id: the owner's site slug} for the records that have an owner with a slug.

        [@ANCHOR: user_websites:fn_mixin_user_site_slugs]
        Verified by [@ANCHOR: test_user_blog_urls_use_the_callsign]
        Read as the user_websites service account: neither the public user nor a portal member may
        read another member's res.users row (see _user_websites_navbar_profile_user), and a
        public page's address is computed for visitors.
        """
        svc = self.env["zero_sudo.security.utils"]._get_service_env(
            "user_websites.user_websites_service_account"
        )
        records = svc[self._name].with_context(active_test=False).browse(self.ids).exists()
        slugs = {}
        for record in records:
            owner = record.owner_user_id or record.user_websites_group_id
            if owner.website_slug:
                slugs[record.id] = owner.website_slug
        return slugs

    def _user_websites_navbar_profile_user(self):
        # [@ANCHOR: mixin_navbar_profile_user]

        # Verified by [@ANCHOR: test_navbar_member_owned_record_public_visitor]
        """The owner of this record, browsed as the user_websites service account.

        Called by layout_inherit_user_navbar on every website page whose
        main_object carries this mixin. The navbar reads the owner's
        website_slug, name, avatar and write_date, and neither the public user
        nor a portal member may read another member's res.users row, so doing
        that through self.owner_user_id was a 403 for every visitor except the
        owner. website.page never showed it only because Odoo serves pages with
        a sudo'd main_object; website_blog's post page and ham_events' event
        page pass the visitor's own record. This resolves the owner the same
        way this module's controllers resolve profile_user.

        Only the owner's id is read in the visitor's own environment, from the
        owned record itself, which the visitor was already allowed to load.
        """
        self.ensure_one()
        owner_id = self.owner_user_id.id
        env_svc = self.env["zero_sudo.security.utils"]._get_service_env(
            "user_websites.user_websites_service_account"
        )
        return env_svc["res.users"].browse(owner_id) if owner_id else False

    def _fold_context_defaults(self, vals_list):
        # [@ANCHOR: user_websites:mixin_fold_context_defaults]
        # Verified by [@ANCHOR: user_websites:test_member_context_defaults]
        """For a member's create(): move every `default_<field>` of the context into the values that lack it, and return
        self without those keys. Odoo applies context defaults inside super().create(), after a member's field
        allow-list, sanitizers and ownership checks, so a default must go through them like a value the member sent."""
        context = dict(self.env.context)
        defaults = {key[len("default_"):]: context.pop(key) for key in list(context) if key.startswith("default_")}
        for vals in vals_list:
            for field, value in defaults.items():
                if field in self._fields:
                    vals.setdefault(field, value)
        return self.with_context(context)

    def _check_not_suspended_publish(self, vals_list, records=None):
        # [@ANCHOR: user_websites:mixin_check_not_suspended_publish]
        # Verified by [@ANCHOR: user_websites:test_suspended_member_cannot_publish_post]
        """Refuse publishing while the member, or the record's owner or group, is suspended from websites."""
        if not any(vals.get("is_published") for vals in vals_list):
            return
        svc = self.env["zero_sudo.security.utils"]._get_service_env("user_websites.user_websites_service_account")
        user_ids = {self.env.uid} | {vals["owner_user_id"] for vals in vals_list if vals.get("owner_user_id")}
        group_ids = {vals["user_websites_group_id"] for vals in vals_list if vals.get("user_websites_group_id")}
        if records:
            user_ids |= set(records.mapped("owner_user_id").ids)
            group_ids |= set(records.mapped("user_websites_group_id").ids)
        if any(svc["res.users"].browse(list(user_ids)).mapped("is_suspended_from_websites")) or any(
            svc["user.websites.group"].browse(list(group_ids)).mapped("is_suspended_from_websites")
        ):
            raise AccessError(_("A suspended site cannot publish."))

    @api.model
    def _check_proxy_ownership_create(self, vals_list):
        # [@ANCHOR: mixin_proxy_ownership_create]

        # # Verified by [@ANCHOR: test_mixin_ownership_validation]

        # # Verified by [@ANCHOR: test_api_armor_mandatory_assignment]

        # # Verified by [@ANCHOR: test_ownership_bypass_group_gates_mixin_create]
        """Validates that the current user is legally allowed to assign the provided ownership, enforces mandatory ownership, and prevents dual ownership."""

        user_id = self.env.user.id
        # group_user_websites_ownership_bypass, not
        # group_user_websites_service_account: the bypass is a capability-only
        # group (no ACL/ir.rule of its own) that the full provisioning group
        # implies, so the provisioning account still passes here while other
        # modules' service accounts no longer need the whole provisioning ACL
        # just to get this one boolean. See security/user_websites_security.xml.
        is_admin = (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_ownership_bypass"
            )
        )

        # A context default_owner_user_id / default_user_websites_group_id fills what the values leave out after this check:
        # count it as sent, so it is checked like any other value.
        for vals in vals_list:
            for field in ("owner_user_id", "user_websites_group_id"):
                if field not in vals and f"default_{field}" in self.env.context:
                    vals[field] = self.env.context[f"default_{field}"]

        # ADR 0078: O(1) Memory Mapping - Pre-fetch all group memberships to prevent N+1 lazy loading queries in the loop
        group_ids = {
            int(vals.get("user_websites_group_id"))
            for vals in vals_list
            if vals.get("user_websites_group_id")
        }
        valid_group_members = {}

        if group_ids and not is_admin:
            try:
                svc_uid = self.env["zero_sudo.security.utils"]._get_service_uid(
                    "user_websites.user_websites_service_account"
                )
                groups = (
                    self.env["user.websites.group"]
                    .with_user(svc_uid)
                    .browse(list(group_ids))
                )
            except AccessError as e:
                # Defer if service account is not yet provisioned during early testing
                _logger.debug(
                    "Service account not found, deferring proxy ownership check: %s",
                    e,
                )
                return
            for group in groups:
                if group.exists():
                    valid_group_members[group.id] = set(group.member_ids.ids)

        for vals in vals_list:
            # ADR-0082: Auto-assign ownership to the current user if missing and they are not a guest
            if (
                not vals.get("owner_user_id")
                and not vals.get("user_websites_group_id")
                and not self.env.user._is_public()
            ):
                vals["owner_user_id"] = user_id
            owner_id = vals.get("owner_user_id")
            group_id = vals.get("user_websites_group_id")

            if owner_id and group_id:
                raise ValidationError(
                    _(
                        "A record cannot be owned by both a user and a group simultaneously."
                    )
                )

            if is_admin:
                continue

            # # Verified by [@ANCHOR: test_api_armor_public_user_must_have_owner]
            if not owner_id and not group_id:
                raise AccessError(
                    _(
                        "You must assign an owner (user or group) when creating this record."
                    )
                )

            if owner_id and int(owner_id) != user_id:
                raise AccessError(
                    _("You cannot create a record owned by another user.")
                )

            if group_id:
                g_id = int(group_id)
                if (
                    g_id not in valid_group_members
                    or user_id not in valid_group_members[g_id]
                ):
                    raise AccessError(
                        _(
                            "You cannot create a record for a group you do not belong to, or the group does not exist."
                        )
                    )

    def _check_proxy_ownership_write(self, vals):
        # [@ANCHOR: mixin_proxy_ownership_write]

        # # Verified by [@ANCHOR: test_mixin_ownership_validation]

        # # Verified by [@ANCHOR: test_api_armor_mutual_exclusion]

        # # Verified by [@ANCHOR: test_ownership_bypass_group_gates_mixin_write]
        """Prevents malicious actors from spoofing or transferring ownership after creation, and prevents admins from creating dual-owned corrupted states."""
        # Same capability-only group as _check_proxy_ownership_create() above.
        if (
            self.env.su
            or self.env.user.has_group("base.group_system")
            or self.env.user.has_group(
                "user_websites.group_user_websites_administrator"
            )
            or self.env.user.has_group(
                "user_websites.group_user_websites_ownership_bypass"
            )
        ):
            if "owner_user_id" in vals or "user_websites_group_id" in vals:
                # ADR 0078: O(1) Memory Mapping - Pre-fetch relations to avoid N+1 queries during lazy load inside the loop
                self.mapped("owner_user_id")
                self.mapped("user_websites_group_id")
                for record in self:
                    new_owner = vals.get(
                        "owner_user_id",
                        record.owner_user_id.id if record.owner_user_id else False,
                    )
                    new_group = vals.get(
                        "user_websites_group_id",
                        (
                            record.user_websites_group_id.id
                            if record.user_websites_group_id
                            else False
                        ),
                    )
                    if new_owner and new_group:
                        raise ValidationError(
                            _(
                                "A record cannot be owned by both a user and a group simultaneously."
                            )
                        )
            return

        if "owner_user_id" in vals or "user_websites_group_id" in vals:
            raise AccessError(
                _("You cannot transfer ownership of a record to another user or group.")
            )
