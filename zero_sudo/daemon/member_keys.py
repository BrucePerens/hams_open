# -*- coding: utf-8 -*-
# This file is part of hams_open, an open source module.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Per-member signing keys derived from one secret-store entry (group `adif`).

A member's key is the HMAC of `adif|<user id>|<salt>` under the store entry `adif.signing_key`; the database holds only
the salt, which is useless without the entry. The store does the computation (`SecretStore.hmac_sign`), so on Tier B the
entry itself never enters the calling process. Plain Python, no `odoo` import: the server and the adif_ingress daemon
both use it."""

import secrets

ADIF_KEY_NAME = "adif.signing_key"


# [@ANCHOR: zero_sudo:member_keys_derive]
def derive_member_key(store, user_id, salt):
    """Hex key for member `user_id` and `salt`. SecretNotFound when the store lacks `adif.signing_key`; a blank salt
    is a ValueError (it would make the key a function of the user id alone)."""
    if not salt:
        raise ValueError("an empty salt")
    return store.hmac_sign(ADIF_KEY_NAME, f"adif|{int(user_id)}|{salt}")


# [@ANCHOR: zero_sudo:member_keys_new_salt]
def new_salt():
    """A fresh random salt; a new one gives the member a new key."""
    return secrets.token_hex(32)
