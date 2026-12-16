# SPDX-License-Identifier: AGPL-3.0-or-later

"""The wizard and list buttons are called over RPC by the view, so each is `@public_rpc`."""
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.rpc_public import MARK
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase


@tagged("post_install", "-at_install")
class TestButtonsDeclared(HamsTransactionCase):
    # Tests [@ANCHOR: COMM_vacuum_analyze]
    # Tests [@ANCHOR: COMM_db_install_extension]
    # Tests [@ANCHOR: COMM_db_explain_query]
    # Tests [@ANCHOR: COMM_db_terminate_backend]
    # Tests [@ANCHOR: COMM_pg_explain_wizard_close]
    # Tests [@ANCHOR: COMM_pg_optimize_wizard]
    # Tests [@ANCHOR: COMM_pg_ha_wizard]
    def test_methods_are_declared_rpc_by_design(self):
        for model, name in [('database.table.stat', 'action_vacuum_analyze'), ('database.query.stat', 'action_install_extension'), ('database.query.stat', 'action_explain_query'), ('database.activity', 'action_terminate_backend'), ('pg.explain.wizard', 'action_close'), ('pg.optimize.wizard', 'action_apply_optimizations'), ('pg.ha.wizard', 'action_generate')]:
            with self.subTest(model=model, method=name):
                defined = [cls.__dict__[name] for cls in type(self.env[model]).mro() if name in cls.__dict__]
                self.assertTrue(any(getattr(function, MARK, None) is not None for function in defined))
