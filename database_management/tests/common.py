# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
"""Test base classes. On hams.com they are the shared Hams classes (process reaper, latency safeguards). On a stock Odoo,
where `zero_sudo` does not exist, they are Odoo's own classes plus the two patch helpers these tests use."""
try:
    from odoo.addons.zero_sudo.tests.common import HamsHttpCase, HamsTransactionCase  # burn-ignore-optional-cross-repo-dep
except ImportError:
    from unittest.mock import patch

    from odoo.tests.common import HttpCase, TransactionCase

    class _PatchHelpers:
        def safe_patch(self, target, *args, **kwargs):
            patcher = patch(target, *args, **kwargs)
            started = patcher.start()
            self.addCleanup(patcher.stop)
            return started

        def safe_patch_object(self, target, attribute, *args, **kwargs):
            patcher = patch.object(target, attribute, *args, **kwargs)
            started = patcher.start()
            self.addCleanup(patcher.stop)
            return started

    class HamsTransactionCase(_PatchHelpers, TransactionCase):
        pass

    class HamsHttpCase(_PatchHelpers, HttpCase):
        pass
