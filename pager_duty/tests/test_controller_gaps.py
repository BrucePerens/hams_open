# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Refusal, malformed-input and happy-path tests for the board, log-search and ping/heartbeat controllers that the
other controller tests leave out: anonymous callers, path scope, the dispatch itself, missing parameters, wrong
HTTP methods."""
import json
from unittest.mock import MagicMock

import redis as real_redis

from odoo.addons.pager_duty.controllers import ping_api
from odoo.addons.zero_sudo.tests.common import HamsHttpCase
from odoo.tests.common import tagged

_LOG = "odoo.addons.pager_duty.controllers.log_api"


def _rpc(**params):
    return {"jsonrpc": "2.0", "method": "call", "params": params}


@tagged("post_install", "-at_install")
class TestPagerControllerGaps(HamsHttpCase):
    def _login(self, login, group):
        self.env["res.users"].create(
            {"name": login, "login": login, "password": login, "group_ids": [(6, 0, [self.env.ref(group).id])]}
        )
        self.env.flush_all()
        self.authenticate(login, login)

    def _admin(self):
        self._login("ctl_gap_admin", "pager_duty.group_pager_admin")

    def _call(self, route, **params):
        response = self.url_open(route, json=_rpc(**params))
        self.assertEqual(response.status_code, 200, route)
        return response.json()

    # --- board ---------------------------------------------------------------------------------------------

    def test_board_anonymous_is_sent_to_login_and_never_to_the_action(self):
        # Tests [@ANCHOR: pager_duty:pager_board_route]
        self.authenticate(None, None)
        response = self.url_open("/pager/board", allow_redirects=False)
        self.assertIn(response.status_code, (302, 303))
        self.assertIn("/web/login", response.headers["Location"])
        self.assertNotIn("action=", response.headers["Location"])

    def test_board_post_without_a_csrf_token_is_a_4xx(self):
        # Tests [@ANCHOR: pager_duty:pager_board_route]
        self._login("ctl_gap_board_user", "base.group_portal")
        response = self.url_open("/pager/board", data={"a": "b"}, allow_redirects=False)
        self.assertTrue(400 <= response.status_code < 500, response.status_code)

    def test_board_ignores_junk_query_parameters_and_a_nul_byte_is_a_4xx(self):
        # Tests [@ANCHOR: pager_duty:pager_board_route]
        self._login("ctl_gap_board_junk", "base.group_portal")
        action = self.env.ref("pager_duty.action_pager_board_client")
        response = self.url_open("/pager/board?action=999&x=" + "a" * 300, allow_redirects=False)
        self.assertIn(response.status_code, (302, 303))
        self.assertTrue(response.headers["Location"].endswith(f"/odoo?action={action.id}"))
        nul = self.url_open("/pager/board?action=%00", allow_redirects=False)
        self.assertTrue(400 <= nul.status_code < 500, nul.status_code)

    # --- log search: authentication and scope ---------------------------------------------------------------

    def test_log_routes_refuse_an_anonymous_caller(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        # Tests [@ANCHOR: pager_duty:search_logs_poll]
        # Tests [@ANCHOR: pager_duty:get_log_files]
        self.authenticate(None, None)
        jobs = self.env["pager.log.search.job"].search_count([])
        for route, params in (
            ("/api/v1/pager/logs/search", {"file_path": "/var/log/syslog", "regex_query": "x"}),
            ("/api/v1/pager/logs/search_poll", {"job_id": "x"}),
            ("/api/v1/pager/logs/files", {}),
        ):
            body = self.url_open(route, json=_rpc(**params)).json()
            self.assertNotIn("result", body, route)
            self.assertIn("error", body, route)
        self.assertEqual(self.env["pager.log.search.job"].search_count([]), jobs)

    def test_log_search_refuses_an_ordinary_internal_user_and_creates_no_job(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        self.env["pager.log.file"].create({"filepath": "/var/log/ctl_gap_plain.log"})
        self._login("ctl_gap_plain", "base.group_user")
        jobs = self.env["pager.log.search.job"].search_count([])
        body = self._call("/api/v1/pager/logs/search", file_path="/var/log/ctl_gap_plain.log", regex_query="x")
        self.assertNotIn("result", body)
        self.assertEqual(body["error"]["data"]["name"], "odoo.exceptions.AccessError")
        self.assertEqual(self.env["pager.log.search.job"].search_count([]), jobs)

    def test_log_search_refuses_paths_outside_the_registered_log_files(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        self.env["pager.log.file"].create({"filepath": "/var/log/ctl_gap_registered.log"})
        self._admin()
        jobs = self.env["pager.log.search.job"].search_count([])
        for path in (
            "/var/log/../etc/passwd",  # dot-dot segment
            "/var/log/ctl_gap_registered.log/../../etc/passwd",
            "/etc/passwd",  # outside /var/log
            "/var/logfoo/x.log",  # prefix of /var/log but not inside it
            "/var/log/ctl_gap_not_registered.log",  # inside /var/log, not registered
            "/var/log",  # the directory itself
            "",
            "relative/path.log",
        ):
            body = self._call("/api/v1/pager/logs/search", file_path=path, regex_query="x")
            self.assertNotIn("result", body, path)
            self.assertEqual(body["error"]["data"]["name"], "odoo.exceptions.AccessError", path)
        self.assertEqual(self.env["pager.log.search.job"].search_count([]), jobs)

    def test_log_search_does_not_follow_a_non_registered_inactive_file(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        self.env["pager.log.file"].create({"filepath": "/var/log/ctl_gap_inactive.log", "active": False})
        self._admin()
        body = self._call("/api/v1/pager/logs/search", file_path="/var/log/ctl_gap_inactive.log", regex_query="x")
        self.assertEqual(body["error"]["data"]["name"], "odoo.exceptions.AccessError")

    # --- log search: happy path, limits, malformed -----------------------------------------------------------

    def test_log_search_dispatches_one_job_to_the_daemon(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        self.env["pager.log.file"].create({"filepath": "/var/log/ctl_gap_ok.log"})
        self._admin()
        mock_redis = self.safe_patch(_LOG + ".redis")
        mock_redis.RedisError = real_redis.RedisError
        self.safe_patch(_LOG + ".redis_pool", MagicMock())
        publish = mock_redis.Redis.return_value.publish
        result = self._call("/api/v1/pager/logs/search", file_path="/var/log/ctl_gap_ok.log", regex_query="ERR.*")["result"]
        job_id = result["job_id"]
        job = self.env["pager.log.search.job"].search([("uuid", "=", job_id)])
        self.assertEqual(job.state, "pending")
        channel, raw = publish.call_args.args
        self.assertEqual(channel, "log_search_req")
        self.assertEqual(json.loads(raw), {"uuid": job_id, "file": "/var/log/ctl_gap_ok.log", "regex": "ERR.*"})

    def test_log_search_takes_a_regex_of_exactly_the_size_limit_and_refuses_one_byte_more(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        self.env["pager.log.file"].create({"filepath": "/var/log/ctl_gap_size.log"})
        self._admin()
        mock_redis = self.safe_patch(_LOG + ".redis")
        mock_redis.RedisError = real_redis.RedisError
        self.safe_patch(_LOG + ".redis_pool", MagicMock())
        ok = self._call("/api/v1/pager/logs/search", file_path="/var/log/ctl_gap_size.log", regex_query="a" * 4096)
        self.assertIn("job_id", ok["result"])
        big = self._call("/api/v1/pager/logs/search", file_path="/var/log/ctl_gap_size.log", regex_query="a" * 4097)
        self.assertIn("error", big["result"])
        self.assertNotIn("job_id", big["result"])

    def test_log_search_and_poll_with_missing_parameters_are_a_clean_error_not_a_500(self):
        # Tests [@ANCHOR: pager_duty:search_logs]
        # Tests [@ANCHOR: pager_duty:search_logs_poll]
        self._admin()
        for route, params in (
            ("/api/v1/pager/logs/search", {}),
            ("/api/v1/pager/logs/search", {"file_path": "/var/log/x"}),
            ("/api/v1/pager/logs/search", {"regex_query": "x"}),
            ("/api/v1/pager/logs/search_poll", {}),
        ):
            body = self._call(route, **params)
            self.assertNotIn("result", body, (route, params))
            self.assertIn("error", body, (route, params))
        # A non-JSON body on a jsonrpc route is a 4xx too.
        response = self.url_open("/api/v1/pager/logs/search_poll", data=b"not json", headers={"Content-Type": "application/json"})
        self.assertLess(response.status_code, 500)

    def test_poll_of_a_done_job_with_an_empty_result_has_no_matches(self):
        # Tests [@ANCHOR: pager_duty:search_logs_poll]
        self.env["pager.log.search.job"].create({"uuid": "ctl-gap-empty", "state": "done"})
        self._admin()
        result = self._call("/api/v1/pager/logs/search_poll", job_id="ctl-gap-empty")["result"]
        self.assertEqual(result, {"status": "done", "matches": []})

    def test_log_files_returns_nothing_when_none_registered_and_is_refused_for_a_plain_user(self):
        # Tests [@ANCHOR: pager_duty:get_log_files]
        self.env["pager.log.file"].search([]).unlink()
        self._admin()
        self.assertEqual(self._call("/api/v1/pager/logs/files")["result"], {"files": []})
        self._login("ctl_gap_files_plain", "base.group_user")
        self.assertEqual(
            self._call("/api/v1/pager/logs/files")["error"]["data"]["name"], "odoo.exceptions.AccessError"
        )

    def test_log_routes_refuse_a_plain_http_get(self):
        # Tests [@ANCHOR: pager_duty:get_log_files]
        self._admin()
        for route in ("/api/v1/pager/logs/files", "/api/v1/pager/logs/search", "/api/v1/pager/logs/search_poll"):
            self.assertTrue(400 <= self.url_open(route).status_code < 500, route)

    # --- ping and heartbeat ----------------------------------------------------------------------------------

    def test_heartbeat_by_post_stamps_the_check_and_an_unknown_uuid_stamps_nothing(self):
        # Tests [@ANCHOR: pager_duty:heartbeat]
        self.authenticate(None, None)
        check = self.env["pager.check"].create({"name": "Gap Heartbeat", "check_type": "heartbeat", "interval": 60})
        other = self.env["pager.check"].create({"name": "Gap Other", "check_type": "heartbeat", "interval": 60})
        self.assertFalse(check.last_heartbeat)
        response = self.url_open(f"/api/v1/pager/heartbeat/{check.heartbeat_uuid}", data={"a": "b"})
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.json(), {"status": "ok"})
        (check | other).invalidate_recordset(["last_heartbeat"])
        self.assertTrue(check.last_heartbeat)
        self.assertFalse(other.last_heartbeat, "only the check whose uuid was given is stamped")
        miss = self.url_open("/api/v1/pager/heartbeat/ctl-gap-unknown", data={"a": "b"})
        self.assertEqual(miss.status_code, 404)
        self.assertEqual(miss.json(), {"err": "not found"})

    def test_heartbeat_with_any_other_method_is_refused_and_stamps_nothing(self):
        # Tests [@ANCHOR: pager_duty:heartbeat]
        check = self.env["pager.check"].create({"name": "Gap Method", "check_type": "heartbeat", "interval": 60})
        for method in ("PUT", "DELETE", "PATCH"):
            response = self.url_open(f"/api/v1/pager/heartbeat/{check.heartbeat_uuid}", method=method)
            self.assertIn(response.status_code, (404, 405), method)
        check.invalidate_recordset(["last_heartbeat"])
        self.assertFalse(check.last_heartbeat)

    def test_heartbeat_429_is_json_and_names_the_limit(self):
        # Tests [@ANCHOR: pager_duty:heartbeat_miss_limit]
        self.safe_patch_object(ping_api, "MISSES_PER_HOUR_NETWORK", 0)
        headers = {"CF-Connecting-IP": "198.18.201.1"}
        response = self.url_open("/api/v1/pager/heartbeat/ctl-gap-limited", headers=headers)
        self.assertEqual(response.status_code, 429)
        self.assertIn("too many", response.json()["err"])
        self.assertEqual(response.headers["Content-Type"].split(";")[0], "application/json")

    def test_ping_ignores_a_body_and_a_huge_query_string(self):
        # Tests [@ANCHOR: pager_duty:ping]
        self.authenticate(None, None)
        response = self.url_open("/api/v1/pager/ping?" + "a=b&" * 2000)
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.json(), {"status": "ok"})
