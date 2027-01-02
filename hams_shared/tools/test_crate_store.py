#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for crate_store.py: real cargo builds of a tiny crate laid out as an unpacked registry crate, in two build directories."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import crate_store  # noqa: E402

WRAPPER = os.path.join(HERE, "crate_store.py")


@unittest.skipUnless(shutil.which("cargo") and shutil.which("rustc"), "cargo and rustc are needed")
class StoreBuildTests(unittest.TestCase):
    def setUp(self):
        # Cargo fills an unset variable from the `[env]` table of any config.toml in CARGO_HOME or above the directory it builds in, so the
        # projects live outside the home directory (/var/tmp, on the disk) with an empty CARGO_HOME: the user's cargo settings stay out.
        self.tmp = tempfile.mkdtemp(prefix="crate-store-test-", dir="/var/tmp")
        self.addCleanup(self._cleanup)
        self.dep = os.path.join(self.tmp, "registry", "src", "index-0", "dep-0.1.0")
        self.app = os.path.join(self.tmp, "app")
        os.makedirs(os.path.join(self.dep, "src"))
        os.makedirs(os.path.join(self.app, "src"))
        self._write(os.path.join(self.dep, "Cargo.toml"), '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n')
        self._write(os.path.join(self.dep, "src", "lib.rs"), 'pub fn f() -> u32 { 1 }\npub fn version() -> &\'static str { env!("CARGO_PKG_VERSION") }\n')
        self._write(os.path.join(self.app, "Cargo.toml"), '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\ndep = { path = "%s" }\n' % self.dep)
        self._write(os.path.join(self.app, "src", "main.rs"), 'fn main() { println!("{} {}", dep::f(), dep::version()); }\n')
        self.store = os.path.join(self.tmp, "store")
        self.env = dict(os.environ, RUSTC_WRAPPER=WRAPPER, HAMS_CRATE_STORE=self.store, HAMS_CRATE_STORE_FREE_FLOOR_GB="0", CARGO_INCREMENTAL="0",
                        CARGO_HOME=os.path.join(self.tmp, "cargo-home"))
        self.env.pop("CARGO_TARGET_DIR", None)

    def _cleanup(self):
        for root, dirs, _files in os.walk(self.tmp):
            for name in dirs:
                os.chmod(os.path.join(root, name), 0o755)
        shutil.rmtree(self.tmp, ignore_errors=True)

    @staticmethod
    def _write(path, text):
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)

    def build(self, target, env=None):
        done = subprocess.run(["cargo", "build", "--offline", "--target-dir", os.path.join(self.tmp, target)], cwd=self.app, env=env or self.env, capture_output=True, text=True)
        return done

    def counts(self):
        with open(os.path.join(self.store, "counts.log"), encoding="utf-8") as handle:
            words = handle.read().split()
        return {word: words.count(word) for word in set(words)}

    def rlib(self, target):
        deps = os.path.join(self.tmp, target, "debug", "deps")
        return [os.path.join(deps, name) for name in os.listdir(deps) if name.startswith("libdep-") and name.endswith(".rlib")][0]

    # Tests [@ANCHOR: crate_store:wrap]
    # Tests [@ANCHOR: crate_store:add_entry]
    # Tests [@ANCHOR: crate_store:use_entry]
    # Tests [@ANCHOR: crate_store:lookup]
    # Tests [@ANCHOR: crate_store:first_key]
    # Tests [@ANCHOR: crate_store:parse]
    def test_a_second_build_directory_links_the_stored_crate_and_the_program_runs(self):
        first = self.build("t1")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual(self.counts().get("stored"), 1, "the registry crate is stored; the application (not a registry crate) is passed through")
        self.assertTrue(os.path.islink(self.rlib("t1")), "after a miss the output is a link into the store")
        second = self.build("t2")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(self.counts().get("hit"), 1)
        link = self.rlib("t2")
        self.assertTrue(os.path.islink(link))
        self.assertEqual(os.path.realpath(link), os.path.realpath(self.rlib("t1")), "both directories link the one stored file")
        self.assertFalse(os.access(os.path.realpath(link), os.W_OK) and os.stat(os.path.realpath(link)).st_mode & 0o222, "entries are read-only")
        ran = subprocess.run([os.path.join(self.tmp, "t2", "debug", "app")], capture_output=True, text=True)
        self.assertEqual(ran.stdout.strip(), "1 0.1.0")
        again = self.build("t2")
        self.assertIn("Finished", again.stderr)
        self.assertEqual(self.counts().get("hit"), 1, "cargo finds the linked crate fresh: the wrapper is not called again")

    def test_a_changed_source_is_compiled_again_and_the_old_entry_is_not_written_through(self):
        self.assertEqual(self.build("t1").returncode, 0)
        old = os.path.realpath(self.rlib("t1"))
        with open(old, "rb") as handle:
            before = handle.read()
        self._write(os.path.join(self.dep, "src", "lib.rs"), 'pub fn f() -> u32 { 2 }\npub fn version() -> &\'static str { env!("CARGO_PKG_VERSION") }\n')
        os.utime(os.path.join(self.dep, "src", "lib.rs"), ns=(10 ** 18 * 2, 10 ** 18 * 2))
        done = self.build("t1")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.counts().get("stored"), 2)
        with open(old, "rb") as handle:
            self.assertEqual(handle.read(), before)
        self.assertNotEqual(os.path.realpath(self.rlib("t1")), old)
        self.assertEqual(subprocess.run([os.path.join(self.tmp, "t1", "debug", "app")], capture_output=True, text=True).stdout.strip(), "2 0.1.0")

    # Tests [@ANCHOR: crate_store:generated_dir]
    def test_a_crate_that_includes_a_file_its_build_script_wrote_is_shared_and_so_are_its_dependents(self):
        gen = os.path.join(self.tmp, "registry", "src", "index-0", "gen-0.1.0")
        os.makedirs(os.path.join(gen, "src"))
        self._write(os.path.join(gen, "Cargo.toml"), '[package]\nname = "gen"\nversion = "0.1.0"\nedition = "2021"\nbuild = "build.rs"\n')
        self._write(os.path.join(gen, "build.rs"), 'fn main() { let o = std::env::var("OUT_DIR").unwrap(); '
                    'std::fs::write(format!("{o}/g.rs"), "pub fn g() -> u32 { 7 }").unwrap(); println!("cargo:rerun-if-changed=build.rs"); }\n')
        self._write(os.path.join(gen, "src", "lib.rs"), 'include!(concat!(env!("OUT_DIR"), "/g.rs"));\n')
        self._write(os.path.join(self.dep, "Cargo.toml"), '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\ngen = { path = "%s" }\n' % gen)
        self._write(os.path.join(self.dep, "src", "lib.rs"), 'pub fn f() -> u32 { gen::g() }\npub fn version() -> &\'static str { "v" }\n')
        first = self.build("t1")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual(self.counts().get("stored"), 2, "the crate with generated code and its dependent")
        second = self.build("t2")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(self.counts().get("hit"), 2)
        self.assertEqual(subprocess.run([os.path.join(self.tmp, "t2", "debug", "app")], capture_output=True, text=True).stdout.strip(), "7 v")
        deps = os.path.join(self.tmp, "t2", "debug", "deps")
        with open([os.path.join(deps, name) for name in os.listdir(deps) if name.startswith("gen-") and name.endswith(".d")][0], encoding="utf-8") as handle:
            text = handle.read()
        self.assertIn(os.path.join(self.tmp, "t2", "debug", "build"), text, "the dep-info of a hit names THIS build directory's generated file")
        self.assertNotIn(os.path.join(self.tmp, "t1"), text)
        # Different generated content in a third directory: no hit for the crate, a new entry.
        self._write(os.path.join(gen, "build.rs"), 'fn main() { let o = std::env::var("OUT_DIR").unwrap(); '
                    'std::fs::write(format!("{o}/g.rs"), "pub fn g() -> u32 { 8 }").unwrap(); println!("cargo:rerun-if-changed=build.rs"); }\n')
        third = self.build("t3")
        self.assertEqual(third.returncode, 0, third.stderr)
        self.assertEqual(subprocess.run([os.path.join(self.tmp, "t3", "debug", "app")], capture_output=True, text=True).stdout.strip(), "8 v")

    # Tests [@ANCHOR: crate_store:own_copy]
    def test_a_hit_that_depends_on_a_crate_compiled_here_is_fresh_at_the_next_build(self):
        # cargo calls a crate stale when a dependency's output is newer than its own. A crate that is not stored (here a path crate;
        # in real builds every proc macro and build script) is compiled anew in each build directory, so a hit that depends on one
        # must have an output of this directory's own age, not only links to files made earlier elsewhere.
        helper = os.path.join(self.tmp, "helper")
        os.makedirs(os.path.join(helper, "src"))
        self._write(os.path.join(helper, "Cargo.toml"), '[package]\nname = "helper"\nversion = "0.1.0"\nedition = "2021"\n')
        self._write(os.path.join(helper, "src", "lib.rs"), "pub fn h() -> u32 { 5 }\n")
        self._write(os.path.join(self.dep, "Cargo.toml"), '[package]\nname = "dep"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nhelper = { path = "%s" }\n' % helper)
        self._write(os.path.join(self.dep, "src", "lib.rs"), 'pub fn f() -> u32 { helper::h() }\npub fn version() -> &\'static str { "v" }\n')
        self.assertEqual(self.build("t1").returncode, 0)
        second = self.build("t2")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(self.counts().get("hit"), 1)
        with open(os.path.join(self.store, "counts.log"), encoding="utf-8") as handle:
            calls = len(handle.read().split())
        again = self.build("t2")
        self.assertEqual(again.returncode, 0, again.stderr)
        with open(os.path.join(self.store, "counts.log"), encoding="utf-8") as handle:
            self.assertEqual(len(handle.read().split()), calls, "nothing is compiled or looked up again: " + again.stderr)
        self.assertTrue(os.path.islink(self.rlib("t2")), "the rlib is a link into the store")
        rmeta = self.rlib("t2")[:-len("rlib")] + "rmeta"
        self.assertFalse(os.path.islink(rmeta), "the rmeta is this directory's own file, with this build's time")
        self.assertEqual(subprocess.run([os.path.join(self.tmp, "t2", "debug", "app")], capture_output=True, text=True).stdout.strip(), "5 v")

    # Tests [@ANCHOR: crate_store:store_root]
    def test_without_the_store_variable_or_the_floor_the_wrapper_stops_and_names_it(self):
        for missing in ("HAMS_CRATE_STORE", "HAMS_CRATE_STORE_FREE_FLOOR_GB"):
            env = dict(self.env)
            del env[missing]
            done = self.build("t-" + missing, env)
            self.assertNotEqual(done.returncode, 0)
            self.assertIn(missing, done.stderr)

    def test_a_disk_under_the_floor_adds_nothing_builds_anyway_and_leaves_an_alert(self):
        done = self.build("t1", dict(self.env, HAMS_CRATE_STORE_FREE_FLOOR_GB="100000000"))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(os.listdir(os.path.join(self.store, "objects")), [])
        self.assertFalse(os.path.islink(self.rlib("t1")))
        with open(os.path.join(self.store, "ALERT"), encoding="utf-8") as handle:
            self.assertIn("below the floor", handle.read())


    def test_a_store_that_cannot_be_written_leaves_the_outputs_in_place_and_the_build_passes(self):
        objects = os.path.join(crate_store.store_root({"HAMS_CRATE_STORE": self.store}), "objects")
        os.chmod(objects, 0o555)
        self.addCleanup(os.chmod, objects, 0o755)
        if os.access(objects, os.W_OK):
            self.skipTest("running as a user that permissions do not stop")
        done = self.build("t1")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.counts().get("store-error"), 1)
        self.assertFalse(os.path.islink(self.rlib("t1")), "the compiler's own output is back in the build directory")
        self.assertEqual(subprocess.run([os.path.join(self.tmp, "t1", "debug", "app")], capture_output=True, text=True).stdout.strip(), "1 0.1.0")
        with open(os.path.join(self.store, "ALERT"), encoding="utf-8") as handle:
            self.assertIn("could not store dep", handle.read())
        self.assertEqual([name for name in os.listdir(os.path.join(self.store, "tmp")) if name.startswith("entry-")], [])


class GiveTests(unittest.TestCase):
    """test.py's sandbox runs the wrapper as root (it cannot be run as root here: geteuid and chown are replaced)."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="crate-store-give-", dir="/var/tmp")
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.given = []

    def as_root(self):
        return mock.patch.multiple(crate_store.os, geteuid=lambda: 0, chown=lambda path, uid, gid, **_kw: self.given.append((path, uid, gid)))

    # Tests [@ANCHOR: crate_store:give]
    def test_everything_root_makes_in_the_store_is_given_to_the_store_owner_before_it_has_its_name(self):
        owner = os.stat(self.tmp)
        with self.as_root():
            root = crate_store.store_root({"HAMS_CRATE_STORE": os.path.join(self.tmp, "store")})
            self.assertEqual({os.path.basename(path) for path, _u, _g in self.given}, {"objects", "manifests", "used", "builds", "tmp"})
            del self.given[:]
            crate_store.register(root, os.path.join(self.tmp, "build"))
            crate_store._touch(os.path.join(root, "used", "entry"))
            crate_store._count(root, "hit")
        self.assertEqual(len(self.given), 3)
        for path, uid, gid in self.given:
            self.assertEqual((uid, gid), (owner.st_uid, owner.st_gid))
            self.assertRegex(os.path.basename(path), r"\.\d+\.\d+$", "the owner is set on the temporary name, never on a published file")
        self.assertTrue(os.path.isfile(os.path.join(root, "used", "entry")))
        self.assertEqual(sorted(os.listdir(os.path.join(root, "used"))), ["entry"])
        with open(os.path.join(root, "counts.log"), encoding="utf-8") as handle:
            self.assertEqual(handle.read(), "hit\n")

    # Tests [@ANCHOR: crate_store:give]
    def test_a_user_that_is_not_root_changes_no_owner(self):
        with mock.patch.multiple(crate_store.os, geteuid=lambda: 1000, chown=lambda *a, **k: self.fail("chown")):
            crate_store.give(os.path.join(self.tmp, "x"))


class CleanerOverlayWorkTests(unittest.TestCase):
    # Tests [@ANCHOR: crate_store_clean:linked_entries]
    @unittest.skipIf(os.geteuid() == 0, "root can read a mode 000 directory")
    def test_an_overlay_work_directory_in_a_build_is_passed_over_and_any_other_unreadable_one_is_not(self):
        import crate_store_clean

        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)  # added first, so it runs after the chmods below
        root = crate_store.store_root({"HAMS_CRATE_STORE": os.path.join(tmp, "store")})
        build = os.path.join(tmp, "build")
        closed = os.path.join(build, "scratch", "work", "work")
        os.makedirs(closed)
        crate_store.register(root, build)
        os.chmod(closed, 0)
        self.addCleanup(os.chmod, closed, 0o755)
        self.assertEqual(crate_store_clean.linked_entries(root), set())
        other = os.path.join(build, "private")
        os.mkdir(other)
        os.chmod(other, 0)
        self.addCleanup(os.chmod, other, 0o755)
        with self.assertRaises(crate_store_clean.Unreadable):
            crate_store_clean.linked_entries(root)


class PureTests(unittest.TestCase):
    # Tests [@ANCHOR: crate_store:parse]
    def test_only_a_registry_library_with_an_output_directory_is_handled(self):
        base = ["--crate-name", "dep", "--edition=2021", "/c/registry/src/i/dep-1.0.0/src/lib.rs", "--crate-type", "lib", "--emit=dep-info,metadata,link",
                "-C", "extra-filename=-abc", "--out-dir", "/t/debug/deps", "-L", "dependency=/t/debug/deps", "--extern", "x=/t/debug/deps/libx-1.rmeta"]
        info = crate_store.parse(base)
        self.assertEqual((info["name"], info["extra"], info["out"], info["externs"]), ("dep", "-abc", "/t/debug/deps", [("x", "/t/debug/deps/libx-1.rmeta")]))
        self.assertIsNone(crate_store.parse([arg.replace("/c/registry/src/i/dep-1.0.0", "/work/mycrate") for arg in base]), "a workspace crate")
        self.assertIsNone(crate_store.parse([arg.replace("lib", "bin") if arg == "lib" else arg for arg in base]), "a binary")
        self.assertIsNone(crate_store.parse([arg.replace("lib", "proc-macro") if arg == "lib" else arg for arg in base]), "a proc macro")
        self.assertIsNone(crate_store.parse(base + ["--test"]))
        self.assertIsNone(crate_store.parse(base + ["-C", "incremental=/t/debug/incremental"]))
        self.assertIsNone(crate_store._normal_args(base + ["-L", "native=/t/debug/build/dep-1/out"], info), "another path of the build directory")
        self.assertNotIn("/t/", " ".join(crate_store._normal_args(base, info)))

    # Tests [@ANCHOR: crate_store:register]
    def test_register_writes_one_note_per_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = crate_store.store_root({"HAMS_CRATE_STORE": os.path.join(tmp, "store")})
            for _ in range(2):
                crate_store.register(root, os.path.join(tmp, "layer"))
            crate_store.register(root, os.path.join(tmp, "other"))
            notes = sorted(open(os.path.join(root, "builds", name), encoding="utf-8").read() for name in os.listdir(os.path.join(root, "builds")))
        self.assertEqual(notes, [os.path.join(tmp, "layer") + "\n", os.path.join(tmp, "other") + "\n"])

    def test_the_counts_file_starts_anew_at_its_size_limit(self):
        with tempfile.TemporaryDirectory() as tmp:
            with open(os.path.join(tmp, "counts.log"), "w", encoding="utf-8") as handle:
                handle.write("hit\n" * (crate_store.COUNTS_MAX_BYTES // 4))
            crate_store._count(tmp, "stored")
            with open(os.path.join(tmp, "counts.log"), encoding="utf-8") as handle:
                self.assertEqual(handle.read(), "stored\n")
            self.assertEqual(os.path.getsize(os.path.join(tmp, "counts.log.1")), crate_store.COUNTS_MAX_BYTES)

    def test_the_floor_must_be_a_finite_number_of_zero_or_more(self):
        self.assertEqual(crate_store._floor_gb({"HAMS_CRATE_STORE_FREE_FLOOR_GB": "60"}), 60.0)
        for bad in ({}, {"HAMS_CRATE_STORE_FREE_FLOOR_GB": ""}, {"HAMS_CRATE_STORE_FREE_FLOOR_GB": "nan"}, {"HAMS_CRATE_STORE_FREE_FLOOR_GB": "inf"},
                    {"HAMS_CRATE_STORE_FREE_FLOOR_GB": "-1"}, {"HAMS_CRATE_STORE_FREE_FLOOR_GB": "sixty"}):
            with self.assertRaises(crate_store.StoreError) as caught:
                crate_store._floor_gb(bad)
            self.assertIn("HAMS_CRATE_STORE_FREE_FLOOR_GB", str(caught.exception))

    # Tests [@ANCHOR: crate_store:read_dep_info]
    def test_dep_info_gives_the_files_and_the_environment_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "x.d")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write("/t/x.d: /c/src/lib.rs /c/src/a\\ b.rs\n\n/t/libx.rlib: /c/src/lib.rs /c/src/a\\ b.rs\n\n/c/src/lib.rs:\n\n# env-dep:CARGO_PKG_VERSION=1.0.0\n# env-dep:UNSET\n")
            files, envs = crate_store.read_dep_info(path)
        self.assertEqual(files, ["/c/src/lib.rs", "/c/src/a b.rs"])
        self.assertEqual(envs, {"CARGO_PKG_VERSION": "1.0.0", "UNSET": None})
        self.assertEqual(json.loads(json.dumps(envs)), envs)


if __name__ == "__main__":
    unittest.main()
