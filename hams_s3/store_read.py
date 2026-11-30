# SPDX-License-Identifier: AGPL-3.0-or-later
"""The one place the OCA S3 adapter gets the secret key from. install_oca_storage.py patches the adapter's
`_aws_bucket_params` to call this instead of reading `backend.aws_secret_access_key`."""

from odoo.addons.hams_s3.models.res_config_settings import STORE_GROUP, STORE_NAME
from odoo.addons.zero_sudo.models.module_secrets import group_enabled, store_secret


# [@ANCHOR: hams_s3_store_read_aws_secret]
def aws_secret_access_key(backend):
    """The S3 secret key for `backend` (a storage.backend record). With group `hams_s3` listed it is the secret store's
    value (SecretNotFound if the store lacks it: fail fast, never the database row); otherwise the record's own field."""
    if group_enabled(STORE_GROUP):
        return store_secret(STORE_NAME)
    return backend.aws_secret_access_key
