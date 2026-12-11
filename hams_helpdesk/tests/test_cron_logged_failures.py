# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Edges of the cron hook (models/ir_cron_exception.py): which logged failures count, and the per-run cap."""
import logging
from concurrent.futures import ThreadPoolExecutor

from odoo.tests.common import tagged

from odoo.addons.hams_helpdesk.models import ir_cron_exception
from odoo.addons.zero_sudo.tests.common import HamsTransactionCase
from odoo.addons.zero_sudo.tests.real_transaction import RealTransactionCase

_logger = logging.getLogger(__name__)


@tagged("post_install", "-at_install", "standard")
class TestCronLoggedFailures(HamsTransactionCase):
    # Tests [@ANCHOR: hams_helpdesk:exc_cron_logged_failures]
    # Tests [@ANCHOR: hams_helpdesk:exc_cron_logged_failures_emit]
    def test_only_errors_with_an_exception_from_this_thread_are_kept(self):
        handler = ir_cron_exception._LoggedFailures()
        log = logging.getLogger("hams_helpdesk.test_cron_logged_failures")
        log.propagate = False
        log.setLevel(logging.DEBUG)
        log.addHandler(handler)
        self.addCleanup(log.removeHandler, handler)
        try:
            raise ZeroDivisionError("mine")
        except ZeroDivisionError:
            log.warning("below ERROR: a handled warning", exc_info=True)
            log.error("ERROR with the exception", exc_info=True)
        log.error("ERROR with no exception attached")

        def from_another_thread():
            try:
                raise ValueError("theirs")
            except ValueError:
                log.exception("another thread's failure")

        with ThreadPoolExecutor(max_workers=1) as pool:
            pool.submit(from_another_thread).result()
        self.assertEqual([type(e) for e in handler.caught], [ZeroDivisionError])


@tagged("post_install", "-at_install", "standard")
class TestCronCallbackReports(RealTransactionCase):
    # _callback commits, so these run on real transactions; the crons they make are removed again.
    # Tests [@ANCHOR: hams_helpdesk:exc_ir_cron_callback]
    def make_cron(self, name, code):
        cron = self.env["ir.cron"].create(
            {
                "name": name,
                "model_id": self.env.ref("base.model_res_partner").id,
                "state": "code",
                "code": code,
                "interval_number": 1,
                "interval_type": "days",
                "active": False,
            }
        )
        self.env.cr.commit()
        self.addCleanup(self.remove_cron, cron.id)
        return cron

    def remove_cron(self, cron_id):
        self.env.cr.rollback()
        self.env["ir.cron"].browse(cron_id).unlink()
        self.env.cr.commit()

    def test_a_job_that_logs_many_handled_failures_reports_at_most_the_cap(self):
        reported = []
        self.safe_patch_object(
            ir_cron_exception, "report_exception", side_effect=lambda registry, exc, *a, **k: reported.append(exc)
        )

        def logs_many(_model):
            for number in range(ir_cron_exception.MAX_LOGGED_PER_RUN + 3):
                try:
                    raise ValueError("record %d" % number)
                except ValueError:
                    _logger.exception("record %d failed", number)

        self.safe_patch_object(type(self.env["res.partner"]), "hunt_logs_many", new=logs_many, create=True)
        cron = self.make_cron("Cap test job", "model.hunt_logs_many()")
        cron._callback(cron.cron_name, cron.ir_actions_server_id.id)
        self.assertEqual(len(reported), ir_cron_exception.MAX_LOGGED_PER_RUN)
        self.assertEqual([str(e) for e in reported], ["record %d" % n for n in range(len(reported))])

    def test_a_job_that_logs_nothing_reports_nothing_and_the_handler_is_removed(self):
        reported = []
        self.safe_patch_object(
            ir_cron_exception, "report_exception", side_effect=lambda registry, exc, *a, **k: reported.append(exc)
        )
        before = list(logging.getLogger().handlers)
        self.safe_patch_object(type(self.env["res.partner"]), "hunt_quiet", new=lambda _m: None, create=True)
        cron = self.make_cron("Quiet job", "model.hunt_quiet()")
        cron._callback(cron.cron_name, cron.ir_actions_server_id.id)
        self.assertFalse(reported)
        self.assertEqual(logging.getLogger().handlers, before)
