# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Hostile input to the Pager Duty endpoints that outsiders and daemons call: the heartbeat URL, the domain push, and the
JSON-2 methods the monitor uses (report_status, feed_stamp). Whatever the input, the answer is a refusal or a 404, never a 500,
and no input reaches a record it should not."""
import json

from odoo.exceptions import AccessError, MissingError, ValidationError
from odoo.tests.common import tagged

from odoo.addons.zero_sudo.tests.common import HamsHttpCase, HamsTransactionCase

_IDENTITY = "hostile-input-test-identity"
_JSONRPC = {"Content-Type": "application/json"}


def _rpc(**params):
    return json.dumps({"jsonrpc": "2.0", "method": "call", "params": params}).encode()


@tagged("post_install", "-at_install")
class TestHostileHeartbeat(HamsHttpCase):
    # Tests [@ANCHOR: pager_duty:heartbeat]

    def test_a_hostile_uuid_is_a_404_never_a_500(self):
        for uuid in ("%00", "a%00b", "x" * 5000, "%FF%FE", "..%2f..", "0" * 40, "%E2%80%AE", "9" * 5000, "a b", "'%20OR%201=1"):
            for method in ("GET", "POST"):
                with self.subTest(uuid=uuid[:20], method=method):
                    response = self.url_open(f"/api/v1/pager/heartbeat/{uuid}", data=b"x" if method == "POST" else None, timeout=30)
                    self.assertIn(response.status_code, (404, 400, 414), response.text[:200])

    def test_a_body_on_a_heartbeat_is_ignored(self):
        response = self.url_open("/api/v1/pager/heartbeat/no-such-uuid", data=b"\x00" * 100000,
                                 headers={"Content-Type": "application/json"})
        self.assertEqual(response.status_code, 404)


@tagged("post_install", "-at_install")
class TestHostileDomainPush(HamsHttpCase):
    # Tests [@ANCHOR: pager_duty:update_domains]

    def setUp(self):
        super().setUp()
        self.env["ir.config_parameter"].set_param("pager_duty.domain_api_identity", _IDENTITY)

    def _push(self, **params):
        return self.url_open("/api/v1/pager_duty/update_domains", data=_rpc(**params), headers=_JSONRPC, timeout=60)

    def test_a_wrong_or_oddly_typed_identity_is_refused_with_no_error(self):
        for identity in (None, "", "wrong", "é" * 300, 0, 1.5, [], {}, ["x"], {"a": 1}, True, "\x00", _IDENTITY + "\x00", "9" * 5000):
            with self.subTest(identity=repr(identity)[:30]):
                response = self._push(domains=["a.example"], api_identity=identity)
                self.assertLess(response.status_code, 500, response.text[:200])
                self.assertNotEqual(response.json().get("result", {}).get("status"), "success", response.text[:200])

    def test_a_bad_malformed_or_missing_body_is_never_a_500(self):
        for body, content_type in (
            (b"", "application/json"), (b"{", "application/json"), (b"\x00", "application/json"), (b"[]", "application/json"),
            (b'{"params":[1,2]}', "application/json"), (b'{"params":null}', "application/json"),
            (b'{"jsonrpc":"2.0","method":"call","params":{"domains":"x","api_identity":"x"}}', "text/plain"),
            (b'{"jsonrpc":"2.0","method":"call","params":{"domains":{"a":1}}}', "application/x-www-form-urlencoded"),
            (b"\xff\xfe", "application/json"), (b"[" * 100000, "application/json"),
        ):
            with self.subTest(body=body[:20], content_type=content_type):
                response = self.url_open("/api/v1/pager_duty/update_domains", data=body, headers={"Content-Type": content_type}, timeout=60)
                self.assertLess(response.status_code, 500, response.text[:200])

    def test_a_right_identity_with_a_bad_domain_list_changes_nothing(self):
        check = self.env["pager.check"].create({"name": "hostile certbot", "check_type": "certbot", "target": "keep.example"})
        for domains in ("a.example", {"a": 1}, 5, [1], [None], [["a"]], ["a,b"], [""], ["x" * 254], ["a.example"] * 20001,
                        ["a.example\x00"]):
            with self.subTest(domains=repr(domains)[:30]):
                response = self._push(domains=domains, api_identity=_IDENTITY)
                self.assertLess(response.status_code, 500, response.text[:200])
                self.assertNotEqual(response.json().get("result", {}).get("status"), "success", response.text[:200])
        self.assertEqual(self.env["pager.check"].browse(check.id).target, "keep.example")


@tagged("post_install", "-at_install")
class TestHostileJson2(HamsHttpCase):
    # Tests [@ANCHOR: pager_duty:pager_check_report_status]
    # Tests [@ANCHOR: pager_duty:pager_check_feed_stamp]

    def test_report_status_and_feed_stamp_refuse_callers_without_a_key(self):
        for method, body in (
            ("report_status", {"ids": [1], "passing": True}), ("report_status", {"ids": [10**30], "passing": "x"}),
            ("report_status", {"ids": "x"}), ("feed_stamp", {"name": "noaa"}), ("feed_stamp", {"name": "\x00"}),
            ("feed_stamp", {"name": ["x"]}), ("feed_stamp", {"name": "x" * 100000}),
        ):
            for headers in ({}, {"Authorization": "Bearer wrong"}, {"Authorization": "Bearer ÿ"}, {"Authorization": "Bearer " + "A" * 5000},
                            {"Authorization": "Basic %%%"}):
                with self.subTest(method=method, headers=list(headers.values())[:1]):
                    response = self.url_open(f"/json/2/pager.check/{method}", data=json.dumps(body).encode(),
                                             headers=dict(headers, **{"Content-Type": "application/json"}), timeout=30)
                    self.assertIn(response.status_code, (401, 403, 404), response.text[:200])

    def test_an_unlisted_json_2_call_with_a_huge_id_in_the_path_is_not_a_500(self):
        for path in ("/json/2/pager.check/report_status/" + "9" * 5000, "/json/2/pager.check%00/report_status", "/json/2/" + "a" * 5000):
            response = self.url_open(path, data=b"{}", headers=_JSONRPC, timeout=30)
            self.assertLess(response.status_code, 500, path[:60])


@tagged("post_install", "-at_install")
class TestHostileMonitorMethods(HamsTransactionCase):
    # Tests [@ANCHOR: pager_duty:pager_check_report_status]
    # Tests [@ANCHOR: pager_duty:pager_check_feed_stamp]

    def setUp(self):
        super().setUp()
        self.uid = self.env["zero_sudo.security.utils"]._get_service_uid("pager_duty.user_pager_service_internal")
        self.check = self.env["pager.check"].create({"name": "hostile status", "check_type": "system", "target": "cpu"})

    def test_feed_stamp_refuses_every_name_that_is_not_a_feed(self):
        checks = self.env["pager.check"].with_user(self.uid)
        for name in (None, 5, ["a"], {"a": 1}, "", "\x00", "a\x00", "A", "-a", "a b", "a/b", "a\n", "x" * 65, "é", "a'; DROP", True):
            with self.subTest(name=repr(name)[:20]):
                with self.assertRaises(ValidationError):
                    checks.feed_stamp(name)

    def test_report_status_takes_any_value_as_a_flag_and_writes_only_status(self):
        for passing in (None, "", "0", [], {}, 1.5, "\x00", object):
            with self.subTest(passing=repr(passing)):
                self.check.with_user(self.uid).report_status(passing)
                self.assertIn(self.check.status, ("passing", "failing"))

    def test_report_status_on_ids_that_do_not_exist_writes_nothing_and_is_not_a_server_error(self):
        checks = self.env["pager.check"].with_user(self.uid)
        before = self.check.last_run
        for ids in ([2**31 + 5], [2**62], [-1], [0]):
            with self.subTest(ids=ids):
                errors = []
                try:
                    checks.browse(ids).report_status(True)
                except (MissingError, AccessError) as error:
                    errors.append(error)
                self.assertLessEqual(len(errors), 1)  # a refusal or a quiet no-op, never another exception type
        self.assertEqual(self.check.last_run, before)
