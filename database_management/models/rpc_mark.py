# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The `@public_rpc` mark, defined here so this module runs on a stock Odoo.

It sets the attribute `hams_rpc_guard` reads, under the decorator name its source scanner recognises, the same as
`zero_sudo.public_rpc`. Without that guard the attribute does nothing: Odoo already serves these methods over RPC.
"""


# [@ANCHOR: database_management:public_rpc]
def public_rpc(func):
    """Declare a model method that the views call over RPC, for any signed-in internal user."""
    func._hams_public_rpc = {"portal": False, "clients": ()}
    return func
