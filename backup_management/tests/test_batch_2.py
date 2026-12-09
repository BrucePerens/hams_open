# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
from odoo.tests.common import tagged
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.exceptions import UserError
import psycopg2
from odoo.tools import mute_logger
import json


@tagged("post_install", "-at_install")
class TestBatch2Fixes(HamsTransactionCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.env.user.group_ids |= cls.env.ref("backup_management.group_backup_admin")
        cls.config1 = cls.env["backup.config"].create({
            "name": "Config 1",
            "engine": "kopia",
            "target_path": "/var/lib/odoo/backups/test_kopia1",
            "storage_type": "local",
        })
        cls.config_pg = cls.env["backup.config"].create({
            "name": "Config PG",
            "engine": "pgbackrest",
            "target_path": "my_stanza",
            "storage_type": "local",
        })

    def test_sql_constraints_config(self):
        # We need to verify that we cannot create duplicate names
        # In Odoo, _sql_constraints raises IntegrityError via psycopg2
        with self.assertRaises(psycopg2.IntegrityError), mute_logger('odoo.sql_db'):
            with self.env.cr.savepoint():
                self.env["backup.config"].create({
                    "name": "Config 1", # Duplicate
                    "engine": "kopia",
                    "target_path": "/var/lib/odoo/backups/dup",
                    "storage_type": "local",
                })
                self.env.flush_all()

    def test_sql_constraints_snapshot(self):
        self.env["backup.snapshot"].create({
            "config_id": self.config1.id,
            "snapshot_id": "snap123",
        })
        with self.assertRaises(psycopg2.IntegrityError), mute_logger('odoo.sql_db'):
            with self.env.cr.savepoint():
                self.env["backup.snapshot"].create({
                    "config_id": self.config1.id,
                    "snapshot_id": "snap123", # Duplicate for same config
                })
                self.env.flush_all()

    def test_kopia_start_time_offset_stored_as_utc(self):
        # Tests [@ANCHOR: backup_management:kopia_start_time_utc]
        # explain 11 G04: kopia writes the host's UTC offset; the stored time must be UTC.
        data_kopia = [
            {"id": "snap_off", "startTime": "2026-12-04T22:00:00.123456789-08:00", "rootEntry": {"summ": {"size": 1}}},
            {"id": "snap_z", "startTime": "2026-12-05T06:00:00Z", "rootEntry": {"summ": {"size": 1}}},
        ]
        self.config1._process_snapshot_data(data_kopia, "kopia")
        snaps = self.env["backup.snapshot"].search([("snapshot_id", "in", ["snap_off", "snap_z"])])
        self.assertEqual(len(snaps), 2)
        self.assertEqual({str(t) for t in snaps.mapped("start_time")}, {"2026-12-05 06:00:00"})

    def test_upsert_crash_empty_string(self):
        # Mock payload with empty start time
        data_kopia = [{
            "id": "snap_empty",
            "startTime": "",
            "rootEntry": {"summ": {"size": 100}}
        }]
        
        # This shouldn't crash
        self.config1._process_snapshot_data(data_kopia, "kopia")

        snap = self.env["backup.snapshot"].search([("snapshot_id", "=", "snap_empty")])
        self.assertEqual(len(snap), 1)
        # Real bug found live, 2026-10-01: upsert_backup_snapshots()'s own raw SQL INSERT
        # never set `name` at all (it's a Python-level default= on the model, which a direct
        # SQL insert never goes through) -- every snapshot this procedure ever wrote read
        # back name/display_name as False. Fixed to reuse snapshot_id as name.
        self.assertEqual(snap.name, "snap_empty")

    def test_public_snapshot_ingestion_wrapper_records_the_snapshots(self):
        # Tests [@ANCHOR: backup_management:COMM_action_process_snapshot_data]
        # The worker calls this method over JSON-2 after a sync_snapshots job. Odoo refuses to
        # expose any method whose name starts with an underscore, so the public name must exist
        # and must do the ingestion itself, not only the private helper behind it.
        data_kopia = [{
            "id": "snap_via_public_wrapper",
            "startTime": "2026-10-01T12:00:00Z",
            "rootEntry": {"summ": {"size": 4096}},
        }]
        self.config1.action_process_snapshot_data(data_kopia, "kopia")
        snap = self.env["backup.snapshot"].search([("snapshot_id", "=", "snap_via_public_wrapper")])
        self.assertEqual(len(snap), 1)
        self.assertEqual(snap.config_id, self.config1)
        self.assertEqual(snap.size_bytes, 4096)

    def test_kopia_snapshot_with_failed_files_is_partial_and_size_is_read(self):
        # Tests [@ANCHOR: backup_management:COMM_upsert_snapshots_roundtrip_optimization]
        # Real `kopia snapshot list --json` shape: the size is rootEntry.summ.size, failed files are summ.numFailed.
        data_kopia = [
            {"id": "snap_ok", "startTime": "2026-10-01T12:00:00Z", "rootEntry": {"summ": {"size": 3, "numFailed": 0}}},
            {"id": "snap_bad", "startTime": "2026-10-02T12:00:00Z", "rootEntry": {"summ": {"size": 5, "numFailed": 2}}},
        ]
        self.config1._process_snapshot_data(data_kopia, "kopia")
        ok = self.env["backup.snapshot"].search([("snapshot_id", "=", "snap_ok")])
        bad = self.env["backup.snapshot"].search([("snapshot_id", "=", "snap_bad")])
        self.assertEqual((ok.size_bytes, ok.status), (3, "completed"))
        self.assertEqual((bad.size_bytes, bad.status), (5, "partial"))

    def test_public_snapshot_ingestion_wrapper_needs_exactly_one_config(self):
        # Tests [@ANCHOR: backup_management:COMM_action_process_snapshot_data]
        with self.assertRaises(ValueError):
            (self.config1 | self.config_pg).action_process_snapshot_data([], "kopia")

    def test_upsert_crash_false(self):
        data_pg = [{
            "backup": [{
                "label": "snap_false",
                "timestamp": {"start": False},
                "info": {"size": 200}
            }]
        }]
        
        # This shouldn't crash
        self.config_pg._process_snapshot_data(data_pg, "pgbackrest")

        snap = self.env["backup.snapshot"].search([("snapshot_id", "=", "snap_false")])
        self.assertEqual(len(snap), 1)
        self.assertEqual(snap.name, "snap_false")

    def test_pgbackrest_start_time_outside_the_supported_years_is_no_time_not_a_crash(self):
        # pgbackrest's JSON is parsed as is: a start of 2**62, 1e18 or -1e18 raised out of datetime.fromtimestamp
        # (OverflowError/OSError/ValueError) and no snapshot of that run was recorded. The snapshot is kept with no time.
        bad = [2 ** 62, 10 ** 18, -(10 ** 18), 1e999, "soon"]
        data_pg = [{"backup": [
            {"label": f"snap_bad_time_{i}", "timestamp": {"start": value}, "info": {"size": 1}} for i, value in enumerate(bad)
        ] + [{"label": "snap_good_time", "timestamp": {"start": 1_700_000_000}, "info": {"size": 2}}]}]
        self.config_pg._process_snapshot_data(data_pg, "pgbackrest")
        snaps = self.env["backup.snapshot"].search([("snapshot_id", "like", "snap_bad_time_")])
        self.assertEqual(len(snaps), len(bad))
        self.assertEqual(snaps.mapped("start_time"), [False] * len(bad))
        good = self.env["backup.snapshot"].search([("snapshot_id", "=", "snap_good_time")])
        self.assertEqual(len(good), 1)
        self.assertEqual(str(good.start_time), "2023-11-14 22:13:20")

    def test_restore_wizard_validation(self):
        # Tests [@ANCHOR: backup_management:restore_wizard_refuses_pgbackrest]
        # Tests [@ANCHOR: backup_management:restore_wizard_engine]
        # Updated 2026-10-01: a pgbackrest restore through this wizard now ALWAYS raises
        # UserError, regardless of how well-formed restore_target_path is -- see
        # action_restore()'s own matching comment for why (the restore path is never actually
        # routed through the privileged sidecar that can write PostgreSQL's real data
        # directory). This test used to prove an invalid stanza name was refused but a valid
        # one succeeded; now it proves EVERY pgbackrest restore attempt is refused, which is
        # the whole point of this fix -- a well-formed stanza name is no longer enough to reach
        # the (now-unreachable) cmd_args construction this file's own `elif` branch still
        # documents as a blueprint for the real, future sidecar-routed fix.
        snap = self.env["backup.snapshot"].create({
            "config_id": self.config_pg.id,
            "snapshot_id": "snap_test",
        })
        wizard = self.env["backup.restore.wizard"].create({
            "snapshot_id": snap.id,
            "restore_target_path": "../invalid_stanza",
        })
        # The related, readonly `engine` field exists purely so the view can show the
        # loud pgbackrest warning above -- confirm it actually reflects the snapshot's
        # real engine rather than silently staying blank/wrong.
        self.assertEqual(wizard.engine, "pgbackrest")
        with self.assertRaises(UserError):
            wizard.action_restore()

        wizard.restore_target_path = "valid_stanza_123"
        with self.assertRaises(UserError):
            wizard.action_restore()

    def test_payload_publisher_variables(self):
        # [!] safe_patch() already calls patcher.start() and registers
        # patcher.stop() via addCleanup() -- it returns the installed
        # mock directly, not a context manager. `with self.safe_patch(...)
        # as mock_pub:` "worked" without error (MagicMock auto-supports
        # __enter__/__exit__), but silently bound mock_pub to
        # mock.__enter__.return_value -- an unrelated auto-generated
        # child mock, not the actual mock installed on the module -- so
        # this never actually asserted against the real call.
        mock_pub = self.safe_patch(
            "odoo.addons.backup_management.models.backup_config.publish_to_rabbitmq"
        )
        self.config1.with_env(self.env).action_trigger_backup()
        self.env.cr.postcommit.run()

        mock_pub.assert_called_once()
        payload = json.loads(mock_pub.call_args[0][1])
        self.assertIn("storage_type", payload)
        self.assertIn("bucket_name", payload)
        self.assertIn("endpoint_url", payload)
        self.assertIn("access_key", payload)
        self.assertIn("secret_key", payload)
        self.assertIn("kopia_password", payload)
        self.assertIn("exclude_patterns", payload)

    def test_region_field_reaches_the_published_payload(self):
        # The pgbackrest daemon's own real `config.get('region') or
        # 'us-east-1'` override (daemon/main.py's
        # _pgbackrest_s3_repo_args(), tested there by
        # test_03_region_override_honored) is only usable if backup.config
        # has a `region` field an admin can populate. This proves the
        # model-side half: a non-default region set on the
        # config is carried through to the exact payload key
        # (config["region"]) the daemon's override reads.
        config = self.env["backup.config"].create({
            "name": f"Region Config {self.id()}",
            "engine": "pgbackrest",
            "target_path": "region_test_stanza",
            "storage_type": "s3",
            "region": "eu-central-1",
        })
        mock_pub = self.safe_patch(
            "odoo.addons.backup_management.models.backup_config.publish_to_rabbitmq"
        )
        config.with_env(self.env).action_trigger_backup()
        self.env.cr.postcommit.run()

        mock_pub.assert_called_once()
        payload = json.loads(mock_pub.call_args[0][1])
        self.assertEqual(payload.get("region"), "eu-central-1")

    def test_region_field_defaults_to_falsy_when_unset(self):
        # A config with no region set must still publish a "region" key
        # (so the daemon's `config.get('region') or 'us-east-1'` override
        # sees an explicit falsy value and falls back to the documented
        # default) rather than omitting the key entirely.
        mock_pub = self.safe_patch(
            "odoo.addons.backup_management.models.backup_config.publish_to_rabbitmq"
        )
        self.config1.with_env(self.env).action_trigger_backup()
        self.env.cr.postcommit.run()

        mock_pub.assert_called_once()
        payload = json.loads(mock_pub.call_args[0][1])
        self.assertIn("region", payload)
        self.assertFalse(payload.get("region"))

    def test_kopia_restore_destination_ignores_free_text_target_path(self):
        # action_restore's kopia branch must not build the real filesystem restore destination straight from
        # restore_target_path, a free-text field the ir.rule multi-tenant
        # scoping on backup.snapshot/backup.config never touches. A backup
        # admin scoped to only their own website's snapshots could type
        # another tenant's own target_path basename here, and since Kopia's
        # `restore` writes INTO the given directory, this could clobber
        # another tenant's real backup repository. The destination is
        # derived from backup.job's own database-assigned id instead
        # (immune to injection/traversal by construction), leaving
        # restore_target_path's own field/validation in place but unused
        # for kopia. This asserts the *actual* cmd_args sent to the worker
        # use the job-id-derived path, not the attacker-controlled one --
        # not just that some restore succeeded.
        snap = self.env["backup.snapshot"].create({
            "config_id": self.config1.id,
            "snapshot_id": "snap_restore_dest",
        })
        wizard = self.env["backup.restore.wizard"].create({
            "snapshot_id": snap.id,
            # Deliberately shaped like another tenant's own target_path
            # basename -- not a shell-injection payload (that's covered by
            # test_restore_wizard_validation/test_restore_wizard_security),
            # a plausible *other config's* real destination.
            "restore_target_path": "/var/lib/odoo/backups/test_kopia1",
        })
        mock_pub = self.safe_patch(
            "odoo.addons.backup_management.models.restore_wizard.publish_to_rabbitmq"
        )
        res = wizard.action_restore()
        self.env.cr.postcommit.run()

        mock_pub.assert_called_once()
        payload = json.loads(mock_pub.call_args[0][1])
        job = self.env["backup.job"].browse(res.get("res_id"))
        expected_dest = f"/var/lib/odoo/backups/restore_{job.id}"
        self.assertEqual(
            payload["cmd_args"],
            ["kopia", "restore", "snap_restore_dest", expected_dest],
        )
        self.assertNotIn(wizard.restore_target_path, payload["cmd_args"])
        # The real destination must also be discoverable from the job
        # itself, since the operator's own restore_target_path input no
        # longer says where the data actually went.
        self.assertIn(expected_dest, job.output_log)

    def test_kopia_restore_needs_no_path(self):
        # Tests [@ANCHOR: COMM_backup_trigger_restore]
        # explain 11 G05: no path is asked for; the destination is restore_<job id>.
        snap = self.env["backup.snapshot"].create({"config_id": self.config1.id, "snapshot_id": "snap_no_path"})
        wizard = self.env["backup.restore.wizard"].create({"snapshot_id": snap.id})
        mock_pub = self.safe_patch("odoo.addons.backup_management.models.restore_wizard.publish_to_rabbitmq")
        res = wizard.action_restore()
        self.env.cr.postcommit.run()
        payload = json.loads(mock_pub.call_args[0][1])
        job = self.env["backup.job"].browse(res.get("res_id"))
        self.assertEqual(payload["cmd_args"][-1], f"/var/lib/odoo/backups/restore_{job.id}")

    def test_restore_payload_carries_the_s3_b2_storage_routing_fields(self):
        # Producer/consumer payload-schema contract. daemon/main.py's kopia branch is keyed on cmd[0] == "kopia" AND
        # config.get("storage_type") in ("s3", "b2") -- that is what sets
        # KOPIA_CONFIG_PATH to this backup.config's OWN per-config repository.config
        # and calls _ensure_kopia_s3_repository() before running the command. It
        # covers restore_cmd jobs by design, so action_restore's payload must
        # carry storage_type/bucket_name/endpoint_url/access_key/secret_key;
        # otherwise storage_type is absent, defaults to "local", and every
        # restore of an off-site S3/B2 backup runs against kopia's single GLOBAL
        # default config instead of the bucket the snapshot actually lives in.
        # Asserts on the real payload dict sent to RabbitMQ, so it fails if any of
        # the five fields goes missing again.
        s3_config = self.env["backup.config"].create({
            "name": "Config S3 Restore",
            "engine": "kopia",
            "target_path": "/var/lib/odoo/backups/test_kopia_s3",
            "storage_type": "s3",
            "bucket_name": "hams-offsite-bucket",
            "endpoint_url": "https://s3.us-west-002.backblazeb2.com",
            "access_key": "AKIAEXAMPLEONLY",
        })
        snap = self.env["backup.snapshot"].create({
            "config_id": s3_config.id,
            "snapshot_id": "snap_s3_restore",
        })
        wizard = self.env["backup.restore.wizard"].create({
            "snapshot_id": snap.id,
            "restore_target_path": "/var/lib/odoo/backups/test_kopia_s3",
        })
        mock_pub = self.safe_patch(
            "odoo.addons.backup_management.models.restore_wizard.publish_to_rabbitmq"
        )
        wizard.action_restore()
        self.env.cr.postcommit.run()

        mock_pub.assert_called_once()
        payload = json.loads(mock_pub.call_args[0][1])
        self.assertEqual(payload["storage_type"], "s3")
        self.assertEqual(payload["bucket_name"], "hams-offsite-bucket")
        self.assertEqual(
            payload["endpoint_url"], "https://s3.us-west-002.backblazeb2.com"
        )
        self.assertEqual(payload["access_key"], "AKIAEXAMPLEONLY")
        # Present as a key even when unset, so the daemon's own
        # config.get("secret_key") branch is reached rather than silently absent.
        self.assertIn("secret_key", payload)

