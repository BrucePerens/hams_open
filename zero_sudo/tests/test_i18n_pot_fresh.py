# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Every hams_open module carries an i18n/<module>.pot made by Odoo's own exporter (python, views, QWeb and JS terms), and the
file is current. Odoo only loads i18n/<lang>.po; the .pot is the template translators start from.

The check covers the installed modules that live beside zero_sudo (this repository). With HAMS_POT_OUT=<dir> the test writes the
fresh template of each of them there and does not compare: that is how hams_com's devbox_tools/refresh_pots.py refreshes the
committed files (run it on a hams_open checkout)."""
import io
import os
import re

from odoo.modules import get_module_path
from odoo.tests import tagged
from odoo.tools.translate import trans_export

from .common import HamsTransactionCase

# Project-Id-Version carries the Odoo build date ("Odoo Server 19.0-20261212"), so an Odoo upgrade would change every file.
_HEADER_VOLATILE = re.compile(r'^"(Project-Id-Version|POT-Creation-Date|PO-Revision-Date):.*\n', re.M)


def normalized(text):
    """The template without the header lines that change with the export time or the Odoo build."""
    return _HEADER_VOLATILE.sub("", text)


@tagged("post_install", "-at_install")
class TestI18nPotFresh(HamsTransactionCase):
    def _own_modules(self):
        repo = os.path.dirname(os.path.realpath(get_module_path("zero_sudo")))
        uid = self.env["zero_sudo.security.utils"]._get_service_uid("zero_sudo.odoo_facility_service_internal")
        installed = self.env["ir.module.module"].with_user(uid).search([("state", "=", "installed")])
        return sorted(
            m.name
            for m in installed
            if (path := get_module_path(m.name)) and os.path.dirname(os.path.realpath(path)) == repo
        )

    def _export(self, module):
        buffer = io.BytesIO()
        trans_export(False, [module], buffer, "po", self.env)
        return buffer.getvalue().decode("utf-8")

    def test_normalized_drops_only_the_volatile_headers(self):
        text = (
            '"Project-Id-Version: Odoo Server 19.0-20261208\\n"\n"Report-Msgid-Bugs-To: \\n"\n'
            '"POT-Creation-Date: 2026-01-01 00:00+0000\\n"\nmsgid "a"\n'
        )
        self.assertEqual(normalized(text), '"Report-Msgid-Bugs-To: \\n"\nmsgid "a"\n')

    def test_i18n_pot_is_current_for_every_module(self):
        out = os.environ.get("HAMS_POT_OUT")
        modules = self._own_modules()
        self.assertIn("zero_sudo", modules)
        stale = []
        if out:
            os.makedirs(out, exist_ok=True)
        for module in modules:
            fresh = self._export(module)
            if out:
                with open(os.path.join(out, module + ".pot"), "w", encoding="utf-8") as handle:
                    handle.write(fresh)
                continue
            path = os.path.join(os.path.realpath(get_module_path(module)), "i18n", module + ".pot")
            if not os.path.exists(path):
                stale.append(module + " (missing)")
                continue
            with open(path, encoding="utf-8") as handle:
                if normalized(handle.read()) != normalized(fresh):
                    stale.append(module)
        self.assertFalse(stale, "stale .pot files, run devbox_tools/refresh_pots.py on this checkout: " + ", ".join(stale))
