# SPDX-License-Identifier: GPL-3.0-or-later
"""The yoga-lock-key-bypass shell extension: logic run under gjs, shipping and enabling.

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import configparser
import json
import os
import shutil
import subprocess
import tempfile
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXT = os.path.join(PKG, "gnome-shell/yoga-lock-key-bypass@hams.com")
GJS_SCRIPT = r"""import GLib from 'gi://GLib';
import System from 'system';

const {install, LOCK_KEYVALS} = await import(`file://${System.programArgs[0]}`);
const calls = [];
class Ctx {
    process_key_event_async(...a) { calls.push(['real', a[0]]); a[5]?.(this, 'real-res'); }
    process_key_event_async_finish(res) { return res === 'real-res'; }
}
const undo = install(Ctx.prototype);
const ctx = new Ctx();
const results = [];
const loop = GLib.MainLoop.new(null, false);

ctx.process_key_event_async(0xffe5, 58, 0, -1, null, (c, res) => results.push(['caps', c.process_key_event_async_finish(res)]));
ctx.process_key_event_async(0x61, 30, 0, -1, null, (c, res) => results.push(['a', c.process_key_event_async_finish(res)]));
ctx.process_key_event_async(0xffe5, 58, 0, -1, null);   // no callback (promise style): untouched
GLib.timeout_add(GLib.PRIORITY_DEFAULT, 50, () => { loop.quit(); return GLib.SOURCE_REMOVE; });
loop.run();

undo();
ctx.process_key_event_async(0xffe5, 58, 0, -1, null);
print(JSON.stringify({calls, results, locks: LOCK_KEYVALS.size}));
"""


class LockKeyBypassTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("gjs"), "gjs not installed")
    def test_lock_keys_answered_at_once_other_keys_pass_through(self):
        # Tests [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_install]
        with tempfile.TemporaryDirectory() as d:
            script = os.path.join(d, "run.js")
            with open(script, "w") as f:
                f.write(GJS_SCRIPT)
            r = subprocess.run(["gjs", "-m", script, os.path.join(EXT, "bypass.js")],
                               capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = json.loads(r.stdout)
        # Caps (65509) with a callback never reached the real IBus call; 'a' (97) did; the call without a callback and the
        # one after uninstall did.
        self.assertEqual(out["calls"], [["real", 97], ["real", 65509], ["real", 65509]])
        self.assertEqual(out["results"], [["a", True], ["caps", False]])
        self.assertEqual(out["locks"], 4)

    def test_metadata_names_gnome_48(self):
        with open(os.path.join(EXT, "metadata.json")) as f:
            m = json.load(f)
        self.assertEqual(m["uuid"], "yoga-lock-key-bypass@hams.com")
        self.assertEqual(m["uuid"], os.path.basename(EXT))
        self.assertEqual(m["shell-version"], ["48"])

    def test_extension_class_enable_disable_are_wired(self):
        # Tests [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_extension_class]
        # Tests [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_enable]
        # Tests [@ANCHOR: lenovo_yoga_c940_14iil:js_lockbypass_disable]
        with open(os.path.join(EXT, "extension.js")) as f:
            src = f.read()
        self.assertIn("this._undo = install(IBus.InputContext.prototype)", src)
        self.assertIn("this._undo?.()", src)

    def test_shipped_and_enabled(self):
        with open(os.path.join(PKG, "debian/rules")) as f:
            rules = f.read()
        for name in ("metadata.json", "extension.js", "bypass.js"):
            self.assertIn(f"gnome-shell/yoga-lock-key-bypass@hams.com/{name} "
                          f"$(P)/usr/share/gnome-shell/extensions/yoga-lock-key-bypass@hams.com/{name}", rules)
        cp = configparser.ConfigParser(comment_prefixes=("#",))
        with open(os.path.join(PKG, "dconf.d/50-lenovo-yoga-c940-14iil")) as f:
            cp.read_string(f.read())
        self.assertIn("yoga-lock-key-bypass@hams.com", cp["org/gnome/shell"]["enabled-extensions"])


if __name__ == "__main__":
    unittest.main()
