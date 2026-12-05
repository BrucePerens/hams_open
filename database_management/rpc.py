# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""`public_rpc` marks a model method as callable over RPC for the hams.com RPC guard. On a stock Odoo, which has no
`zero_sudo` module, it does nothing: a public method of a model is callable over RPC anyway."""
try:
    from odoo.addons.zero_sudo import public_rpc  # burn-ignore-optional-cross-repo-dep: optional add-on
except ImportError:

    def public_rpc(func=None, **_options):
        return func if callable(func) else (lambda function: function)
