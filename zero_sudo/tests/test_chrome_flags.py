# -*- coding: utf-8 -*-
# Copyright © Bruce Perens K6BP. All Rights Reserved.
# This software is released under the AGPL-3.0-or-later License.
from odoo.tests import tagged
from odoo.tests.common import BaseCase

from . import common


@tagged("post_install", "-at_install")
class TestChromeNoDiskCache(common.SafePatchMixin, BaseCase):
    def test_spawned_chrome_keeps_no_disk_cache(self):
        # Tests [@ANCHOR: zero_sudo:patched_spawn_chrome]
        cmd = ["chrome", "--headless"]
        self.safe_patch_object(common, "_kill_all_headless_chrome_for_this_uid")
        spawn = self.safe_patch_object(common, "_original_spawn_chrome", return_value=None)
        common._patched_spawn_chrome(None, cmd)
        spawn.assert_called_once_with(None, cmd)
        for flag in ("--disk-cache-dir=/dev/null", "--disk-cache-size=1", "--media-cache-size=1",
                     "--disable-gpu-shader-disk-cache"):
            self.assertIn(flag, cmd)
