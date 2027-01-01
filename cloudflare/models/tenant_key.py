# -*- coding: utf-8 -*-
# Copyright © HAMS project. AGPL-3.0-or-later.
import logging

from psycopg2 import IntegrityError

from odoo import models, fields, api
from odoo.exceptions import ConcurrencyError
from cryptography.fernet import Fernet, InvalidToken

_logger = logging.getLogger(__name__)


# [@ANCHOR: cloudflare_tenant_key_cloudflare_tenant_key]
class CloudflareTenantKey(models.Model):
    _name = "cloudflare.tenant.key"
    _description = "Per-Company Cloudflare Encryption Key (Envelope-Encrypted)"

    # [@ANCHOR: cloudflare:COMM_tenant_key_fields]
    # This module ships to the open source community, where one install
    # commonly serves several unrelated companies/tenants (multi-company
    # Odoo is a normal deployment shape, not an edge case) -- so the
    # Cloudflare Turnstile secret and API token, both encrypted at rest on
    # `website`, must not share one encryption key across every tenant on
    # the instance. A bug or leak exposing one company's key must not
    # expose another's. Envelope encryption gets that without inventing a
    # new secret-distribution mechanism: the single deployment-wide crypto
    # secret (zero_sudo.security.utils._get_crypto_secret(), never itself
    # stored in the DB -- env var, then a local file, then Odoo's
    # admin_passwd) acts as a key-encryption-key (KEK) that wraps a real,
    # randomly-generated, per-company data-encryption-key (DEK) stored
    # here, one row per company. Website secrets are encrypted with the
    # DEK, never the KEK directly.
    name = fields.Char(compute="_compute_name", store=True)
    company_id = fields.Many2one(
        "res.company", required=True, index=True, ondelete="cascade"
    )
    wrapped_key = fields.Char(
        string="Wrapped Per-Company Key",
        required=True,
        groups="base.group_system,cloudflare.group_cloudflare_purge,cloudflare.group_cloudflare_waf,cloudflare.group_cloudflare_tunnel",
    )

    _company_uniq = models.Constraint(
        "unique(company_id)",
        "Only one Cloudflare tenant key is allowed per company.",
    )

    # [@ANCHOR: cloudflare:COMM_tenant_key_compute_name]
    @api.depends("company_id.name")
    def _compute_name(self):
        for rec in self:
            rec.name = f"Cloudflare Tenant Key ({rec.company_id.name})"

    # [@ANCHOR: cloudflare:COMM_tenant_key_get_or_create_fernet]
    @api.model
    def _get_or_create_fernet(self, company):
        """
        Returns a real, usable `Fernet` cipher scoped to `company`,
        generating and wrapping a fresh per-company key on first use.
        Returns None if the deployment-wide KEK isn't configured or is
        malformed, or if an existing wrapped key can't be unwrapped with
        it (matching website.py's own established fail-closed behavior
        for `_get_fernet`, which this replaces).
        """
        kek_material = self.env["zero_sudo.security.utils"]._get_crypto_secret()
        if not kek_material:
            return None
        try:
            # The host key is standard base64 (provisioning); cryptography 51 takes the URL-safe alphabet only. Same bytes.
            kek = Fernet(kek_material.replace("+", "-").replace("/", "_").encode("utf-8"))
        except ValueError as e:
            _logger.warning("Deployment-wide crypto secret is malformed: %s", e)
            return None

        record = self.search([("company_id", "=", company.id)], limit=1)
        if not record:
            dek = Fernet.generate_key()
            wrapped = kek.encrypt(dek).decode("utf-8")
            try:
                with self.env.cr.savepoint():
                    record = self.create(
                        {"company_id": company.id, "wrapped_key": wrapped}
                    )
            except IntegrityError as exc:
                # A simultaneous first read made the row first. Its commit is invisible to this REPEATABLE READ
                # snapshot, so searching again finds nothing: ask Odoo to run the request again.
                raise ConcurrencyError("the company's tenant key was made by a simultaneous request") from exc

        try:
            dek = kek.decrypt(record.wrapped_key.encode("utf-8"))
            return Fernet(dek)
        except (ValueError, InvalidToken) as e:
            _logger.warning(
                "Could not unwrap the Cloudflare tenant key for company %s (id=%s): "
                "%s -- has the deployment-wide crypto secret changed since this key "
                "was wrapped?",
                company.name,
                company.id,
                e,
            )
            return None

    # [@ANCHOR: cloudflare:COMM_tenant_key_fernet_failure]
    @api.model
    def _fernet_failure(self, company):
        """Why `_get_or_create_fernet` returned None: "missing" (no deployment-wide secret), "malformed" (secret is
        not a Fernet key) or "unwrap" (the company's stored key does not unwrap with it). Never returns key material."""
        kek_material = self.env["zero_sudo.security.utils"]._get_crypto_secret()
        if not kek_material:
            return "missing"
        try:
            # The host key is standard base64 (provisioning); cryptography 51 takes the URL-safe alphabet only. Same bytes.
            Fernet(kek_material.replace("+", "-").replace("/", "_").encode("utf-8"))
        except ValueError:
            return "malformed"
        return "unwrap"
