# SPDX-License-Identifier: GPL-3.0-or-later
"""camera-shutter-watch: stream detection from fake sysfs/debugfs trees, and the warn-once-per-stream logic.

Run:  python3 -B -m unittest discover -s hardware/lenovo_yoga_c940_14iil/tests
"""
import importlib.machinery
import importlib.util
import os
import tempfile
import time
import unittest

PKG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
_loader = importlib.machinery.SourceFileLoader("camera_shutter_watch", os.path.join(PKG, "scripts/camera-shutter-watch"))
watch = importlib.util.module_from_spec(importlib.util.spec_from_loader("camera_shutter_watch", _loader))
_loader.exec_module(watch)


def put(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


class ActiveStreamsTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.sys = os.path.join(self.tmp.name, "sys")
        self.dbg = os.path.join(self.tmp.name, "debug")

    def camera(self, alt, frames, bus="3", dev="4", ifn="01"):
        d = os.path.join(self.sys, "devices/usb%s/%s-%s" % (bus, bus, dev))
        put(os.path.join(d, "busnum"), bus + "\n")
        put(os.path.join(d, "devnum"), dev + "\n")
        i = os.path.join(d, "%s-%s:1.%d" % (bus, dev, int(ifn)))
        put(os.path.join(i, "bAlternateSetting"), " %s\n" % alt)
        put(os.path.join(i, "bInterfaceNumber"), ifn + "\n")
        drv = os.path.join(self.sys, "bus/usb/drivers/uvcvideo")
        os.makedirs(drv, exist_ok=True)
        os.symlink(i, os.path.join(drv, os.path.basename(i)))
        put(os.path.join(self.dbg, "usb/uvcvideo/%s-%s-%d/stats" % (bus, dev, int(ifn)), ), (
            "frames:  %d\npackets: 0\nempty:   0\nerrors:  0\ninvalid: 0\n" % frames))

    def scan(self):
        return watch.active_streams(self.sys, self.dbg)

    def test_idle_camera_is_not_a_stream(self):
        self.camera(alt=0, frames=0)
        self.assertEqual(self.scan(), {})

    def test_running_stream_reports_frames(self):
        self.camera(alt=2, frames=17)
        self.assertEqual(self.scan(), {"3-4-1": 17})

    def test_no_uvc_or_no_debugfs_is_empty(self):
        self.assertEqual(self.scan(), {})
        self.camera(alt=1, frames=0)
        os.remove(os.path.join(self.dbg, "usb/uvcvideo/3-4-1/stats"))
        self.assertEqual(self.scan(), {})


class ShutterTests(unittest.TestCase):
    def test_closed_shutter_warns_once_after_three_seconds(self):
        s = watch.Shutter()
        self.assertEqual(s.step({"a": 0}, 100.0), [])
        self.assertEqual(s.step({"a": 0}, 102.0), [])
        self.assertEqual(s.step({"a": 0}, 103.0), ["a"])
        self.assertEqual(s.step({"a": 0}, 110.0), [])

    def test_open_shutter_never_warns(self):
        s = watch.Shutter()
        for t, n in ((0, 0), (1, 5), (2, 35), (5, 120), (9, 300)):
            self.assertEqual(s.step({"a": n}, float(t)), [])

    def test_first_frame_arriving_cancels_the_warning(self):
        s = watch.Shutter()
        s.step({"a": 0}, 0.0)
        self.assertEqual(s.step({"a": 1}, 2.0), [])
        self.assertEqual(s.step({"a": 1}, 9.0), [])

    def test_stale_nonzero_count_with_closed_shutter_warns(self):
        s = watch.Shutter()
        s.step({"a": 40}, 0.0)
        self.assertEqual(s.step({"a": 40}, 3.5), ["a"])

    def test_nothing_active_never_warns(self):
        s = watch.Shutter()
        for t in range(10):
            self.assertEqual(s.step({}, float(t)), [])

    def test_new_stream_warns_again(self):
        s = watch.Shutter()
        s.step({"a": 0}, 0.0)
        self.assertEqual(s.step({"a": 0}, 3.0), ["a"])
        s.step({}, 4.0)
        s.step({"a": 0}, 5.0)
        self.assertEqual(s.step({"a": 0}, 8.0), ["a"])


class NotifyTests(unittest.TestCase):
    def test_a_hung_notify_send_does_not_block_the_watcher(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        stub = os.path.join(d.name, "runuser")
        put(stub, "#!/bin/sh\nsleep 30\n")
        os.chmod(stub, 0o755)
        for obj, name, value in ((watch, "graphical_users", lambda: [("u", 1000)]), (watch, "NOTIFY_TIMEOUT", 0.3),
                                 (os.environ, "PATH", d.name + ":" + os.environ["PATH"])):
            if obj is os.environ:
                self.addCleanup(os.environ.__setitem__, "PATH", os.environ["PATH"])
                os.environ["PATH"] = value
            else:
                self.addCleanup(setattr, obj, name, getattr(obj, name))
                setattr(obj, name, value)
        # Wall clock: CPU time stays near zero while notify() blocks on the hung stub. The stub sleeps 30 s, so any
        # bound under that proves the timeout fired; 20 s leaves room for a loaded machine.
        t = time.monotonic()
        watch.notify()
        self.assertLess(time.monotonic() - t, 20)

    def test_the_child_of_a_hung_runuser_does_not_outlive_the_timeout(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        pidfile = os.path.join(d.name, "notify-send.pid")
        stub = os.path.join(d.name, "runuser")
        # like runuser: starts the command as a child and waits for it
        put(stub, "#!/bin/sh\nsleep 30 &\necho $! > %s\nwait\n" % pidfile)
        os.chmod(stub, 0o755)
        saved = os.environ["PATH"]
        self.addCleanup(os.environ.__setitem__, "PATH", saved)
        os.environ["PATH"] = d.name + ":" + saved
        for name, value in (("graphical_users", lambda: [("u", 1000)]), ("NOTIFY_TIMEOUT", 0.5)):
            self.addCleanup(setattr, watch, name, getattr(watch, name))
            setattr(watch, name, value)
        watch.notify()
        with open(pidfile) as f:
            child = int(f.read())
        for _ in range(50):
            try:
                os.kill(child, 0)
            except ProcessLookupError:
                return
            time.sleep(0.1)
        self.fail("the notify-send stand-in (child of runuser) is still running")


if __name__ == "__main__":
    unittest.main()
