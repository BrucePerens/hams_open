# -*- coding: utf-8 -*-
# Part of Odoo. See LICENSE file for full copyright and licensing details.
#
# This file is part of hams_open, an open source module.
# License: AGPL-3.0
"""Property tests for the custom-domain name check: whatever text is fed in, a name that passes is a plain DNS name. The
list of names is comma-joined into the certbot check target and sent to Cloudflare, so no newline, comma, slash or space may pass."""
import re

from hypothesis import example, given, settings, strategies as st

from odoo.addons.edge_routing.models.domain import _FQDN_RE
from odoo.addons.zero_sudo.tests.hypothesis_profile import register_hams_profile
from odoo.tests import tagged
from odoo.tests.common import BaseCase

register_hams_profile()
_SETTINGS = settings(max_examples=500, deadline=None)

_LABEL = st.text(alphabet="abcxyz019-", min_size=0, max_size=70)
# Mostly DNS-shaped names with a hostile character or length dropped in.
_NAME = st.builds(
    lambda labels, tail: ".".join(labels) + tail,
    st.lists(_LABEL, min_size=0, max_size=6),
    st.sampled_from(["", "\n", "\r\n", " ", ",", "/", "\x00", ".", "-", "١", "\n\n"]),
)
_PLAIN = re.compile(r"[a-z0-9-]{1,63}")


@tagged("post_install", "-at_install")
class TestDomainFqdnProperties(BaseCase):
    # Tests [@ANCHOR: edge_routing:COMM_domain_check_name]

    def test_trailing_newline_is_not_a_domain(self):
        for bad in ("example.com\n", "www.example.com\r\n", "a.b\n\n"):
            self.assertIsNone(_FQDN_RE.fullmatch(bad.lower()), repr(bad))
        self.assertIsNotNone(_FQDN_RE.fullmatch("www.myclub.org"))

    @_SETTINGS
    @given(st.one_of(st.text(max_size=300), _NAME))
    @example("example.com\n")
    def test_a_passing_name_is_a_plain_dns_name(self, name):
        if _FQDN_RE.fullmatch(name.lower()) is None:
            return
        low = name.lower()
        self.assertLessEqual(len(low), 253)
        labels = low.split(".")
        self.assertGreaterEqual(len(labels), 2)
        for label in labels:
            self.assertRegex(label, _PLAIN)
            self.assertFalse(label.startswith("-") or label.endswith("-"), label)
