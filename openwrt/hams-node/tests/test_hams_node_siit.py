# SPDX-License-Identifier: GPL-2.0-or-later
"""Tests for the hams-node-siit script: its Jool files must equal siit_map.gateway_configs."""

import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE.parent / "files" / "usr" / "sbin" / "hams-node-siit"
sys.path.insert(0, str(HERE.parents[2] / "ipv6_siit"))
import siit_map  # noqa: E402

BLOCK = "2001:db8:ab01::/48"


def export(domains):
    return {"block": BLOCK, "domains": domains}


def row(mesh, domain, with_prefix=True):
    prefix = str(siit_map.domain_prefix(BLOCK, domain)) if with_prefix else None
    return {"mesh": mesh, "domain": domain, "prefix96": prefix}


class RenderTests(unittest.TestCase):
    def render(self, data):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        src = pathlib.Path(tmp.name) / "export.json"
        src.write_text(json.dumps(data))
        out = pathlib.Path(tmp.name) / "siit"
        env = dict(os.environ, PATH="%s:%s" % (HERE, os.environ["PATH"]))
        result = subprocess.run(["sh", str(SCRIPT), "render", str(src), str(out)], env=env, capture_output=True, text=True)
        files = {p.stem: p.read_text() for p in out.glob("*.json")} if out.exists() else {}
        return result, files

    def test_files_equal_the_python_generator(self):
        data = export([row("sfmesh", 1), row("pdx-mesh", 7), row("m_3", 65535)])
        result, files = self.render(data)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(files, siit_map.gateway_configs(data))

    def test_unprovisioned_row_is_skipped(self):
        data = export([row("sfmesh", 1), row("later", 2, with_prefix=False)])
        result, files = self.render(data)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(files), ["sfmesh"])

    def test_unsafe_mesh_name_is_not_written(self):
        data = export([row("../evil", 1), row("ok", 2)])
        result, files = self.render(data)
        self.assertEqual(sorted(files), ["ok"])
        self.assertIn("unsafe", result.stderr)

    def test_empty_export_writes_nothing(self):
        result, files = self.render({"block": None, "domains": []})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(files, {})

    def test_retired_mesh_file_is_removed_on_the_next_render(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        env = dict(os.environ, PATH="%s:%s" % (HERE, os.environ["PATH"]))
        out = root / "siit"
        for domains in ([row("sfmesh", 1), row("old", 2)], [row("sfmesh", 1)]):
            (root / "export.json").write_text(json.dumps(export(domains)))
            result = subprocess.run(["sh", str(SCRIPT), "render", str(root / "export.json"), str(out)], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(p.name for p in out.glob("*.json")), ["sfmesh.json"], "apply loads every *.json: a retired mesh's file must go")

    def test_unreadable_garbage_export_keeps_the_files(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        env = dict(os.environ, PATH="%s:%s" % (HERE, os.environ["PATH"]))
        out = root / "siit"
        out.mkdir()
        (out / "sfmesh.json").write_text("{}")
        (root / "export.json").write_text("<html>502 Bad Gateway")
        subprocess.run(["sh", str(SCRIPT), "render", str(root / "export.json"), str(out)], env=env, capture_output=True, text=True)
        self.assertTrue((out / "sfmesh.json").exists(), "a bad download must not remove the running meshes")

    def test_missing_export_file_fails(self):
        result = subprocess.run(["sh", str(SCRIPT), "render", "/nonexistent/x.json", "unused-out"], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)


class ApplyTests(unittest.TestCase):
    def apply(self, jool_exit):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "siit").mkdir()
        (root / "siit" / "a.json").write_text("{}")
        (root / "bin").mkdir()
        fake = root / "bin" / "jool_siit"
        fake.write_text("#!/bin/sh\nexit %d\n" % jool_exit)
        fake.chmod(0o755)
        env = dict(os.environ, PATH="%s:%s" % (root / "bin", os.environ["PATH"]))
        return subprocess.run(["sh", str(SCRIPT), "apply", str(root / "siit")], env=env, capture_output=True, text=True)

    def test_apply_succeeds_when_jool_does(self):
        self.assertEqual(self.apply(0).returncode, 0)

    def test_apply_fails_when_jool_siit_fails(self):
        result = self.apply(1)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("failed", result.stderr)

    def test_apply_removes_only_the_instances_it_loaded_whose_file_is_gone(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        (root / "siit").mkdir()
        for name in ("kept", "retired"):
            (root / "siit" / (name + ".json")).write_text("{}")
        (root / "bin").mkdir()
        fake = root / "bin" / "jool_siit"
        fake.write_text('#!/bin/sh\necho "$*" >> %s\n' % (root / "calls"))
        fake.chmod(0o755)
        env = dict(os.environ, PATH="%s:%s" % (root / "bin", os.environ["PATH"]))
        command = ["sh", str(SCRIPT), "apply", str(root / "siit")]
        subprocess.run(command, env=env, check=True)
        self.assertNotIn("remove", (root / "calls").read_text())
        (root / "siit" / "retired.json").unlink()
        (root / "calls").unlink()
        subprocess.run(command, env=env, check=True)
        self.assertEqual((root / "calls").read_text().splitlines(),
                         ["-i retired instance remove", "file handle %s" % (root / "siit" / "kept.json")])
        (root / "calls").unlink()
        subprocess.run(command, env=env, check=True)
        self.assertNotIn("remove", (root / "calls").read_text(), "a removed instance is forgotten")


if __name__ == "__main__":
    unittest.main()
