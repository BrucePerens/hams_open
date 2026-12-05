# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""The three /api/v1/pager/logs/* routes: wrong credentials, hostile or oversized bodies, and one company's admin
reaching another company's log files or search jobs."""
import json
from unittest.mock import MagicMock

import requests

from odoo.addons.zero_sudo.tests.common import HamsHttpCase, SafePatchMixin
from odoo.tests.common import tagged

_LOG = "odoo.addons.pager_duty.controllers.log_api"
_ROUTES = (
    ("/api/v1/pager/logs/search", {"file_path": "/var/log/lri_a.log", "regex_query": "x"}),
    ("/api/v1/pager/logs/search_poll", {"job_id": "lri-job-a"}),
    ("/api/v1/pager/logs/files", {}),
)


def _rpc(**params):
    return {"jsonrpc": "2.0", "method": "call", "params": params}


@tagged("post_install", "-at_install")
class TestPagerLogRoutesIsolation(HamsHttpCase, SafePatchMixin):
    def setUp(self):
        super().setUp()
        self.company_a = self.env["res.company"].create({"name": "Log Isolation A"})
        self.company_b = self.env["res.company"].create({"name": "Log Isolation B"})
        self.group = self.env.ref("pager_duty.group_pager_admin")
        for login, company in (("lri_admin_a", self.company_a), ("lri_admin_b", self.company_b)):
            self.env["res.users"].create(
                {
                    "name": login,
                    "login": login,
                    "password": login,
                    "company_id": company.id,
                    "company_ids": [(6, 0, [company.id])],
                    "group_ids": [(6, 0, [self.group.id])],
                }
            )
        self.file_a = self.env["pager.log.file"].create(
            {"filepath": "/var/log/lri_a.log", "company_id": self.company_a.id}
        )
        self.file_b = self.env["pager.log.file"].create(
            {"filepath": "/var/log/lri_b.log", "company_id": self.company_b.id}
        )
        self.job_a = self.env["pager.log.search.job"].create(
            {
                "uuid": "lri-job-a",
                "state": "done",
                "company_id": self.company_a.id,
                "result_payload": json.dumps({"matches": ["secret line of company A"]}),
            }
        )
        self.env.flush_all()

    def _post(self, route, **params):
        return self.url_open(route, json=_rpc(**params))

    def _body(self, route, **params):
        response = self._post(route, **params)
        self.assertEqual(response.status_code, 200, route)
        return response.json()

    # --- wrong credentials ---------------------------------------------------------------------------------

    def test_log_routes_refuse_a_wrong_password_and_a_forged_session(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        # Tests [@ANCHOR: pager_duty:search_logs_poll]
        # Tests [@ANCHOR: pager_duty:get_log_files]
        jobs = self.env["pager.log.search.job"].search_count([])
        self.authenticate(None, None)
        self.opener.cookies.set("session_id", "forged-session-id-" + "a" * 40)
        for route, params in _ROUTES:
            body = self._post(route, **params).json()
            self.assertNotIn("result", body, route)
            self.assertIn("error", body, route)
        for header in (
            requests.auth._basic_auth_str("lri_admin_a", "wrong-password"),
            "Bearer not-a-real-api-key",
        ):
            self.opener.cookies.clear()
            for route, params in _ROUTES:
                response = self.url_open(route, json=_rpc(**params), headers={"Authorization": header})
                self.assertLess(response.status_code, 500, route)
                self.assertNotIn("result", response.json(), (route, header[:6]))
        self.assertEqual(self.env["pager.log.search.job"].search_count([]), jobs)

    # --- malformed and oversized bodies --------------------------------------------------------------------

    def test_log_routes_answer_a_malformed_or_oversized_body_with_a_4xx_or_a_clean_error(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        # Tests [@ANCHOR: pager_duty:search_logs_poll]
        # Tests [@ANCHOR: pager_duty:get_log_files]
        self.authenticate("lri_admin_a", "lri_admin_a")
        headers = {"Content-Type": "application/json"}
        nested = "[" * 5000 + "]" * 5000
        bodies = (
            b"",
            b"{",
            b"[]",
            b"null",
            b'{"params": "not-a-dict"}',
            b'{"params": [1, 2]}',
            b'{"jsonrpc": "2.0", "method": "call", "params": {"file_path": ' + nested.encode() + b"}}",
            b'{"jsonrpc": "2.0", "method": "call", "params": {"job_id": "' + b"j" * (5 * 1024 * 1024) + b'"}}',
        )
        for route, _params in _ROUTES:
            for body in bodies:
                response = self.url_open(route, data=body, headers=headers)
                self.assertLess(response.status_code, 500, (route, body[:30]))
                if response.status_code == 200:
                    result = response.json().get("result") or {}
                    self.assertFalse({"job_id", "matches"} & set(result), (route, body[:30]))

    def test_search_refuses_an_oversized_path_and_regex_without_creating_a_job(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        self.authenticate("lri_admin_a", "lri_admin_a")
        jobs = self.env["pager.log.search.job"].search_count([])
        for params in (
            {"file_path": "/var/log/" + "a" * 5000, "regex_query": "x"},
            {"file_path": "/var/log/lri_a.log", "regex_query": "x" * 5000},
            {"file_path": "/var/log/lri_a.log", "regex_query": "x" * (2 * 1024 * 1024)},
        ):
            body = self._body("/api/v1/pager/logs/search", **params)
            self.assertIn("error", body.get("result") or body)
            self.assertNotIn("job_id", body.get("result") or {})
        self.assertEqual(self.env["pager.log.search.job"].search_count([]), jobs)

    # --- cross-tenant --------------------------------------------------------------------------------------

    def test_files_lists_only_the_callers_own_company_files(self):
        # Tests [@ANCHOR: pager_duty:get_log_files]
        self.authenticate("lri_admin_b", "lri_admin_b")
        self.assertEqual(self._body("/api/v1/pager/logs/files")["result"], {"files": ["/var/log/lri_b.log"]})
        self.authenticate("lri_admin_a", "lri_admin_a")
        self.assertEqual(self._body("/api/v1/pager/logs/files")["result"], {"files": ["/var/log/lri_a.log"]})

    def test_poll_does_not_return_another_companys_job(self):
        # Tests [@ANCHOR: pager_duty:search_logs_poll]
        self.authenticate("lri_admin_a", "lri_admin_a")
        own = self._body("/api/v1/pager/logs/search_poll", job_id="lri-job-a")["result"]
        self.assertEqual(own, {"status": "done", "matches": ["secret line of company A"]})
        self.authenticate("lri_admin_b", "lri_admin_b")
        other = self._body("/api/v1/pager/logs/search_poll", job_id="lri-job-a")
        self.assertNotIn("secret line", json.dumps(other))
        self.assertEqual(other["result"], {"error": "Job not found"})

    def test_search_refuses_another_companys_registered_file_and_dispatches_nothing(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        redis_mock = self.safe_patch(f"{_LOG}.redis")
        redis_mock.Redis.return_value = MagicMock()
        self.safe_patch(f"{_LOG}.redis_pool", new=object())
        self.authenticate("lri_admin_b", "lri_admin_b")
        jobs = self.env["pager.log.search.job"].search_count([])
        body = self._body("/api/v1/pager/logs/search", file_path="/var/log/lri_a.log", regex_query="x")
        self.assertNotIn("result", body)
        self.assertEqual(body["error"]["data"]["name"], "odoo.exceptions.AccessError")
        redis_mock.Redis.return_value.publish.assert_not_called()
        self.assertEqual(self.env["pager.log.search.job"].search_count([]), jobs)
