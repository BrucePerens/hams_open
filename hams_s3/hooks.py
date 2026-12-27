# -*- coding: utf-8 -*-
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Registers the service account this module's res_config_settings.py uses in place of .sudo(), and gives its group
# access to OCA's storage.backend (whose own ACL rows name base.group_system only).
import logging

_logger = logging.getLogger(__name__)


def post_init_hook(env):
    # [@ANCHOR: hams_s3_post_init_hook]
    grant_storage_backend_access(env)
    env["daemon.key.registry"].register_daemon(
        daemon_name="S3 Storage Manager",
        user_xml_id="hams_s3.s3_manager_service_internal",
        env_file_path="/opt/hams/etc/keys/s3_manager.env",
    )
    _logger.info("Registered S3 Storage Manager daemon keys.")


def grant_storage_backend_access(env, model_name="storage.backend"):
    # [@ANCHOR: hams_s3_grant_storage_backend_access]
    """Gives group_s3_manager_service read, write and create on `model_name` (OCA's storage.backend; its own
    security file grants base.group_system only, so the service account would get an AccessError). Does nothing
    when the model is not installed yet or the row exists. Returns True when a row was created."""
    if model_name not in env:
        return False
    group = env.ref("hams_s3.group_s3_manager_service")
    access = env["ir.model.access"]
    model = env["ir.model"]._get(model_name)
    if access.search_count([("model_id", "=", model.id), ("group_id", "=", group.id)]):
        return False
    access.create({
        "name": "hams_s3 service account on " + model_name,
        "model_id": model.id,
        "group_id": group.id,
        "perm_read": True,
        "perm_write": True,
        "perm_create": True,
        "perm_unlink": False,
    })
    return True
