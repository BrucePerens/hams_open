# SPDX-License-Identifier: GPL-2.0-or-later
import fcntl
import hashlib
import os
import json
import re
import importlib.util
import pathlib
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("build_repo", HERE / "build_repo.py")
br = importlib.util.module_from_spec(spec)
spec.loader.exec_module(br)

INDEX = "".join('<a href="%s/">x</a>' % v for v in (
    "23.05.6", "24.10.0-rc1", "24.10.6", "24.10.7", "25.12.0-rc5", "25.12.5", "25.12.6", "snapshots"))


def tools_dir():
    for p in (os.path.join(os.environ.get("AGENT_WORK_ROOT") or os.path.expanduser("~/agent_work"), "tools/openwrt-sdk"),):
        for sdk in pathlib.Path(p).glob("openwrt-sdk-*"):
            if (sdk / "staging_dir/host/bin/apk").exists():
                return sdk
    return None


class Discovery(unittest.TestCase):
    # Tests [@ANCHOR: wrt_repo:current_releases]
    def test_newest_two_series_latest_service_release_no_rc(self):
        self.assertEqual(br.current_releases(INDEX), {"24.10": "24.10.7", "25.12": "25.12.6"})

    # Tests [@ANCHOR: wrt_repo:package_format]
    def test_formats(self):
        self.assertEqual(br.package_format("25.12.6"), "apk")
        self.assertEqual(br.package_format("24.10.7"), "ipk")

    # Tests [@ANCHOR: wrt_repo:aredn_releases]
    def test_aredn_releases_crawled(self):
        pages = {
            br.AREDN: '<a href="../">..</a><a href="4/">4</a>',
            br.AREDN + "4/": '<a href="26/">26</a>',
            br.AREDN + "4/26/": '<a href="../">..</a><a href="4.26.10.0/">a</a><a href="4.26.7.0/">b</a>',
        }
        self.assertEqual(br.aredn_releases(pages.__getitem__), ["4.26.7.0", "4.26.10.0"])


class Packages(unittest.TestCase):
    # Tests [@ANCHOR: wrt_repo:packages]
    def test_real_tree_lists_arch_independent_and_reports_compiled(self):
        built, skipped = br.package_names(str(HERE.parent))
        self.assertIn("hams-node", built)
        self.assertIn("hams-node-fw", built)
        self.assertNotIn("ham-proxy", built)
        self.assertIn("ham-proxy", skipped)


class PerArch(unittest.TestCase):
    def swap(self, obj, name, value):
        old = getattr(obj, name)
        setattr(obj, name, value)
        self.addCleanup(setattr, obj, name, old)

    # Tests [@ANCHOR: wrt_repo:compiled_packages]
    def test_real_tree_lists_the_per_arch_packages_with_their_real_names(self):
        self.assertEqual(br.compiled_packages(str(HERE.parent)),
                         {"ham-proxy": ["ham-proxy"], "hams-node-hosts": ["hams-node-hosts"], "hams-node": ["hams-flow-inspect", "hams-rf-tap"],
                          "hams-hub-operator": ["hams-hub-operator"], "hams-node-linkstate": ["hams-node-linkstate"],
                          "hams-ssh": ["hams-dropbear"]})

    # Tests [@ANCHOR: wrt_repo:rust_triple]
    def test_every_openwrt_package_arch_maps_to_a_musl_target_or_none(self):
        want = {"aarch64_cortex-a53": "aarch64-unknown-linux-musl", "x86_64": "x86_64-unknown-linux-musl",
                "arm_cortex-a7": "armv7-unknown-linux-musleabi", "arm_cortex-a9_neon": "armv7-unknown-linux-musleabihf",
                "arm_arm1176jzf-s_vfp": "arm-unknown-linux-musleabihf", "arm_xscale": "armv5te-unknown-linux-musleabi",
                "mipsel_24kc": "mipsel-unknown-linux-musl", "mips_24kc": "mips-unknown-linux-musl",
                "mips64el_mips64r2": "mips64el-unknown-linux-muslabi64", "powerpc_8548": None, "powerpc_464fp": "powerpc-unknown-linux-musl",
                "powerpc64_e5500": "powerpc64-unknown-linux-musl",
                "riscv64_generic": "riscv64gc-unknown-linux-musl", "i386_pentium4": "i686-unknown-linux-musl",
                "armeb_xscale": None, "unknown_arch": None}
        for arch, triple in want.items():
            self.assertEqual(br.rust_triple(arch), triple, arch)

    # Tests [@ANCHOR: wrt_repo:system_openssl]
    def test_system_openssl_only_for_32_bit_powerpc(self):
        self.assertTrue(br.system_openssl("powerpc-unknown-linux-musl"))
        for t in ("powerpc64-unknown-linux-musl", "mips-unknown-linux-musl", None):
            self.assertFalse(br.system_openssl(t), t)

    # Tests [@ANCHOR: wrt_repo:build_arch]
    def test_linkstate_gets_the_rust_target_and_on_32_bit_powerpc_the_sdk_openssl(self):
        cmds = []

        def fake_sdk(rel, target, work, src):
            sdk = pathlib.Path(work) / "sdk"
            (sdk / "bin/packages/x/hams").mkdir(parents=True)
            (sdk / "staging_dir/target-powerpc_musl/usr").mkdir(parents=True)
            return str(sdk)
        self.swap(br, "get_sdk", fake_sdk)
        self.swap(br, "run", lambda cmd, **kw: cmds.append(cmd))
        self.swap(br, "rust_ready", lambda triple: "")
        for arch, triple, ssl in (("aarch64_generic", "aarch64-unknown-linux-musl", False), ("powerpc_464fp", "powerpc-unknown-linux-musl", True)):
            del cmds[:]
            with tempfile.TemporaryDirectory() as t:
                br.build_arch_packages("25.12.6", arch, ["a/b"], "/src", t, {"hams-node-linkstate": ["hams-node-linkstate"]}, 2, "/dl")
            make = next(c for c in cmds if "-C" in c and c[c.index("-C") + 1].endswith("/hams-node-linkstate"))
            self.assertIn("RUST_TARGET=" + triple, make)
            self.assertEqual(any(a.startswith("OPENSSL_DIR=") for a in make), ssl)

    # Tests [@ANCHOR: wrt_repo:arch_targets]
    def test_targets_json_gives_the_targets_of_each_arch(self):
        self.assertEqual(br.arch_targets('{"ath79/generic": "mips_24kc", "ramips/mt7621": "mipsel_24kc", "realtek/rtl838x": "mips_24kc"}'),
                         {"mips_24kc": ["ath79/generic", "realtek/rtl838x"], "mipsel_24kc": ["ramips/mt7621"]})

    # Tests [@ANCHOR: wrt_repo:rust_ready]
    def test_rust_ready_uses_prebuilt_std_or_falls_back_to_build_std(self):
        def fake(listed, add_ok):
            def sub(cmd, **kw):
                out = " ".join(listed) if cmd[0] == "rustc" else ""
                return subprocess.CompletedProcess(cmd, 0 if (cmd[0] != "rustup" or add_ok) else 1, stdout=out)
            return sub
        calls = []
        self.swap(br.subprocess, "run", fake(["aarch64-unknown-linux-musl"], True))
        self.assertEqual(br.rust_ready("aarch64-unknown-linux-musl"), "")
        self.swap(br.subprocess, "run", fake(["mipsel-unknown-linux-musl"], False))
        self.swap(br, "run", lambda cmd, **kw: calls.append(cmd))
        self.assertEqual(br.rust_ready("mipsel-unknown-linux-musl"), "1")
        self.assertIn("nightly", calls[0])

    # Tests [@ANCHOR: wrt_repo:get_sdk]
    def test_get_sdk_checks_the_sha256_and_links_the_feed(self):
        data = b"sdk-bytes"
        listing = '<a href="openwrt-sdk-1-x.Linux-x86_64.tar.zst">x</a>'
        sums = "%s *openwrt-sdk-1-x.Linux-x86_64.tar.zst\n" % hashlib.sha256(data).hexdigest()
        pages = {"https://downloads.openwrt.org/releases/1.0.0/targets/a/b/": listing,
                 "https://downloads.openwrt.org/releases/1.0.0/targets/a/b/sha256sums": sums,
                 "https://downloads.openwrt.org/releases/1.0.0/targets/a/b/openwrt-sdk-1-x.Linux-x86_64.tar.zst": data}

        def fetch(url, binary=False):
            return pages[url]

        cmds = []

        def run(cmd, **kw):
            cmds.append(cmd)
            if cmd[0] == "tar":
                sdk = pathlib.Path(cmd[-1]) / "openwrt-sdk-1-x.Linux-x86_64"
                sdk.mkdir()
                (sdk / "feeds.conf.default").write_text("src-git base x\n")
        self.swap(br, "fetch", fetch)
        self.swap(br, "run", run)
        with tempfile.TemporaryDirectory() as t:
            sdk = br.get_sdk("1.0.0", "a/b", t, "/src/hams_open/openwrt")
            self.assertIn("src-link hams /src/hams_open/openwrt", pathlib.Path(sdk, "feeds.conf").read_text())
            self.assertIn(["./scripts/feeds", "install", "luci-base"], cmds)
            pages["https://downloads.openwrt.org/releases/1.0.0/targets/a/b/openwrt-sdk-1-x.Linux-x86_64.tar.zst"] = b"tampered"
            with self.assertRaises(RuntimeError):
                br.get_sdk("1.0.0", "a/b", t, "/src")

    # Tests [@ANCHOR: wrt_repo:build_sdk]
    def test_build_sdk_gives_the_compile_a_placeholder_inspector_binary(self):
        cmds = []

        def fake_sdk(rel, target, work, src):
            sdk = pathlib.Path(work) / "sdk"
            sdk.mkdir()
            return str(sdk)

        def run(cmd, **kw):
            cmds.append(cmd)
            if cmd[0] == "make" and any(a.startswith("HAMS_FLOW_INSPECT_DIST=") for a in cmd):
                dist = next(a for a in cmd if a.startswith("HAMS_FLOW_INSPECT_DIST=")).split("=", 1)[1]
                self.assertTrue(os.path.isfile(os.path.join(dist, "x86_64-unknown-linux-musl", "hams_flow_inspect")))
        self.swap(br, "get_sdk", fake_sdk)
        self.swap(br, "run", run)
        self.swap(br, "copy_tools", lambda sdk, tools: None)
        with tempfile.TemporaryDirectory() as t:
            work = os.path.join(t, "w")
            os.makedirs(work)
            br.build_openwrt_packages("25.12.6", "/nonexistent-src", work, ["hams-node"], 2)
        self.assertTrue(any(c[0] == "make" and "package/hams-node/compile" in c for c in cmds))

    # Tests [@ANCHOR: wrt_repo:build_sdk]
    def test_build_sdk_compiles_every_package_with_its_own_directory(self):
        cmds = []
        self.swap(br, "get_sdk", lambda rel, target, work, src: work)
        self.swap(br, "run", lambda cmd, **kw: cmds.append(cmd))
        self.swap(br, "copy_tools", lambda sdk, tools: None)
        with tempfile.TemporaryDirectory() as t:
            os.makedirs(os.path.join(t, "src/openwrt/luci-app-hams-node"))
            work = os.path.join(t, "w")
            os.makedirs(work)
            br.build_openwrt_packages("25.12.6", os.path.join(t, "src"), work, ["hams-node-dns", "luci-app-hams-node"], 2)
        make = next(c for c in cmds if "package/hams-node/compile" in c)
        self.assertIn("package/luci-app-hams-node/compile", make)
        self.assertNotIn("package/hams-node-dns/compile", make)  # a subpackage of hams-node, not a directory

    # Tests [@ANCHOR: wrt_repo:build_static]
    def test_build_flow_inspect_uses_lld_or_the_sdk_gcc_and_lays_out_the_dist(self):
        calls = []

        def run(cmd, **kw):
            calls.append((cmd, kw["env"]))
            tdir = cmd[cmd.index("--target-dir") + 1]
            triple = cmd[cmd.index("--target") + 1]
            os.makedirs(os.path.join(tdir, triple, "release"))
            pathlib.Path(tdir, triple, "release/hams_flow_inspect").write_text("bin")
        self.swap(br, "run", run)
        with tempfile.TemporaryDirectory() as t:
            sdk = os.path.join(t, "sdk")
            os.makedirs(os.path.join(sdk, "staging_dir/toolchain-x/bin"))
            pathlib.Path(sdk, "staging_dir/toolchain-x/bin/mipsel-openwrt-linux-musl-gcc").write_text("")
            br.build_static("/src", sdk, "x86_64-unknown-linux-musl", "", os.path.join(t, "d1"), "hams_flow_inspect")
            self.assertTrue(os.path.isfile(os.path.join(t, "d1/x86_64-unknown-linux-musl/hams_flow_inspect")))
            self.assertEqual(calls[0][1]["CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER"], "rust-lld")
            self.assertIn("target-feature=+crt-static", calls[0][1]["RUSTFLAGS"])
            br.build_static("/src", sdk, "mipsel-unknown-linux-musl", "1", os.path.join(t, "d2"), "hams_flow_inspect")
            self.assertIn("+nightly", calls[1][0])
            self.assertTrue(calls[1][1]["CARGO_TARGET_MIPSEL_UNKNOWN_LINUX_MUSL_LINKER"].endswith("mipsel-openwrt-linux-musl-gcc"))

    # Tests [@ANCHOR: wrt_repo:build_static]
    def test_build_flow_inspect_without_an_sdk_gcc_raises_runtime_error(self):
        self.swap(br, "run", lambda cmd, **kw: None)
        with tempfile.TemporaryDirectory() as t:
            with self.assertRaises(RuntimeError):
                br.build_static("/src", t, "mipsel-unknown-linux-musl", "1", os.path.join(t, "d"), "hams_flow_inspect")

    # Tests [@ANCHOR: wrt_repo:build_arch]
    def test_build_arch_uses_each_packages_own_makefile_and_reports_failures(self):
        cmds = []

        def fake_sdk(rel, target, work, src):
            sdk = pathlib.Path(work) / "sdk"
            (sdk / "bin/packages/x/hams").mkdir(parents=True)
            return str(sdk)

        def run(cmd, **kw):
            cmds.append(cmd)
            if "-C" in cmd and cmd[cmd.index("-C") + 1].endswith("/ham-proxy"):
                raise RuntimeError("make failed (2)")
            if "-C" in cmd:
                top = cmd[cmd.index("-C") + 1].rsplit("/", 1)[1]
                names = {"hams-ssh": ["hams-dropbear"], "hams-node": ["hams-flow-inspect", "hams-rf-tap"]}.get(top, [top])
                for name in names:
                    pathlib.Path(kw["cwd"], "bin/packages/x/hams/%s-1.0-r1.apk" % name).write_text("x")
        compiled = {"ham-proxy": ["ham-proxy"], "hams-node-hosts": ["hams-node-hosts"], "hams-ssh": ["hams-dropbear"],
                    "hams-node": ["hams-flow-inspect", "hams-rf-tap"]}

        def static(src, sdk, triple, std, dist, crate):
            cmds.append(["static", crate])
            if crate == "hams_rf_tap":
                raise RuntimeError("cargo failed (101)")
        self.swap(br, "get_sdk", fake_sdk)
        self.swap(br, "run", run)
        self.swap(br, "rust_ready", lambda triple: "")
        self.swap(br, "build_static", static)
        with tempfile.TemporaryDirectory() as t:
            out, why = br.build_arch_packages("25.12.6", "aarch64_generic", ["a/b"], "/src", t, compiled, 2, "/dl")
            self.assertEqual(sorted(os.listdir(out)), ["hams-dropbear-1.0-r1.apk", "hams-flow-inspect-1.0-r1.apk", "hams-node-hosts-1.0-r1.apk"])
            self.assertEqual(why, {"ham-proxy": "make failed (2)", "hams-rf-tap": "cargo failed (101)"})
            self.assertFalse(os.path.exists(os.path.join(t, "sdk")))
        builds = [c for c in cmds if "-C" in c]
        self.assertTrue(all("compile" in c for c in builds))
        hfi = next(c for c in builds if c[c.index("-C") + 1].endswith("/hams-node"))
        self.assertIn("HFI_TRIPLE=aarch64-unknown-linux-musl", hfi)
        self.assertIn("HRT_TRIPLE=aarch64-unknown-linux-musl", hfi)
        self.assertEqual(len([c for c in builds if c[c.index("-C") + 1].endswith("/hams-node")]), 1)
        self.assertTrue(any(a.startswith("HAMS_FLOW_INSPECT_DIST=") for a in hfi))
        self.assertIn("RUST_TARGET=aarch64-unknown-linux-musl", next(c for c in builds if "RUST_TARGET=aarch64-unknown-linux-musl" in c))
        self.assertFalse(any(any("RUST_TARGET" in a for a in c) for c in builds if c[c.index("-C") + 1].endswith("hams-ssh")))
        with tempfile.TemporaryDirectory() as t:
            _out, why = br.build_arch_packages("25.12.6", "armeb_xscale", ["a/b"], "/src", t, compiled, 2, "/dl")
            self.assertEqual(why["ham-proxy"], "Rust has no musl target for armeb_xscale")


class Helpers(unittest.TestCase):
    # Tests [@ANCHOR: wrt_repo:hrefs]
    # Tests [@ANCHOR: wrt_repo:vkey]
    def test_listing_links_and_version_order(self):
        self.assertEqual(br.hrefs('<a href="../">u</a><a href="a/">a</a><a href="http://x/">x</a><a href="?C=N">s</a>'), ["a/"])
        self.assertLess(br.vkey("4.9.1.0"), br.vkey("4.26.0.0"))

    # Tests [@ANCHOR: wrt_repo:fetch]
    def test_fetch_reads_text_and_bytes(self):
        with tempfile.TemporaryDirectory() as d:
            f = pathlib.Path(d) / "x"
            f.write_bytes(b"hi")
            self.assertEqual(br.fetch(f.as_uri()), "hi")
            self.assertEqual(br.fetch(f.as_uri(), binary=True), b"hi")

    # Tests [@ANCHOR: wrt_repo:run]
    def test_run_raises_on_failure(self):
        br.run(["true"])
        with self.assertRaises(RuntimeError):
            br.run(["false"])

    # Tests [@ANCHOR: wrt_repo:free_gb]
    # Tests [@ANCHOR: wrt_repo:write_json]
    def test_free_space_and_json_write(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertGreater(br.free_gb(d), 0)
            p = pathlib.Path(d) / "s.json"
            br.write_json(str(p), {"a": 1})
            self.assertEqual(p.read_text().split(), ["{", '"a":', "1", "}"])

    # Tests [@ANCHOR: wrt_repo:main]
    def test_a_second_run_while_one_builds_does_nothing(self):
        with tempfile.TemporaryDirectory() as d:
            work = pathlib.Path(d) / "w"
            work.mkdir()
            with open(work / "lock", "w") as fh:
                fcntl.flock(fh, fcntl.LOCK_EX)
                self.assertEqual(br.main(["--src", d, "--out", d + "/o", "--work", str(work), "--apk-key", "k", "--usign-key", "u"]), 0)

    # Tests [@ANCHOR: wrt_repo:main]
    def test_aredn_site_down_does_not_stop_the_run_and_is_reported(self):
        with tempfile.TemporaryDirectory() as d:
            d = pathlib.Path(d)
            (d / "src/openwrt").mkdir(parents=True)
            (d / "u.sec.pub").write_text("pub")
            subprocess.run(["openssl", "ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", str(d / "k.pem")],
                           check=True, stderr=subprocess.DEVNULL)
            tree = br.tree_id(str(d / "src/openwrt"))
            (d / "o").mkdir()
            (d / "o/state.json").write_text(json.dumps({"openwrt": {"24.10": {"release": "24.10.7", "tree": tree},
                                                                     "25.12": {"release": "25.12.6", "tree": tree}}}))
            (d / "releases.html").write_text(INDEX)
            for name, url in (("OPENWRT", (d / "releases.html").as_uri()), ("AREDN", (d / "absent/").as_uri())):
                self.addCleanup(setattr, br, name, getattr(br, name))
                setattr(br, name, url)  # OpenWrt's listing is a local file; AREDN's does not exist
            self.assertEqual(br.main(["--src", str(d / "src"), "--out", str(d / "o"), "--work", str(d / "w"),
                                      "--apk-key", str(d / "k.pem"), "--usign-key", str(d / "u.sec")]), 0)
            self.assertIn("not readable", json.loads((d / "o/index.json").read_text())["report"]["aredn"]["error"])


class SeriesSwap(unittest.TestCase):
    # Tests [@ANCHOR: wrt_repo:main]
    def test_a_series_that_fails_part_way_leaves_the_served_one_alone(self):
        with tempfile.TemporaryDirectory() as d:
            d = pathlib.Path(d)
            (d / "src/openwrt").mkdir(parents=True)
            (d / "u.sec.pub").write_text("pub")
            subprocess.run(["openssl", "ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", str(d / "k.pem")],
                           check=True, stderr=subprocess.DEVNULL)
            served = d / "o/openwrt/25.12/x86_64"
            served.mkdir(parents=True)
            (served / "old.apk").write_text("old")
            (d / "releases.html").write_text('<a href="25.12.6/">x</a>')

            def stops_after_all(_fmt, _files, out, *_keys):
                if not out.endswith("all"):
                    raise RuntimeError("stopped")
                os.makedirs(out)

            def built(_rel, _src, work, _names, _jobs):
                os.makedirs(os.path.join(work, "built"))
                return os.path.join(work, "built")

            for name, value in (("OPENWRT", (d / "releases.html").as_uri()), ("build_openwrt_packages", built),
                                ("publish_feed", stops_after_all), ("arch_targets", lambda _j: {}),
                                ("build_arch_packages", lambda *a: (str(d), {})),
                                ("fetch", lambda url: '<a href="x86_64/">x</a>' if url.endswith("/packages/")
                                 else '<a href="25.12.6/">x</a>')):
                self.addCleanup(setattr, br, name, getattr(br, name))
                setattr(br, name, value)
            self.assertEqual(br.main(["--src", str(d / "src"), "--out", str(d / "o"), "--work", str(d / "w"), "--no-aredn",
                                      "--apk-key", str(d / "k.pem"), "--usign-key", str(d / "u.sec")]), 0)
            self.assertEqual((served / "old.apk").read_text(), "old")
            self.assertIn("stopped", json.loads((d / "o/index.json").read_text())["report"]["openwrt/25.12"]["error"])


class OpensslRustPackageDepends(unittest.TestCase):
    def test_packages_linking_vendored_openssl_depend_on_libatomic(self):
        """On 32-bit mips, arm and powerpc those binaries need libatomic.so.1, and the SDK refuses to package them without the dependency."""
        for name in ("ham-proxy", "hams-hub-operator", "hams-node-linkstate"):
            text = (HERE.parent / name / "Makefile").read_text(encoding="utf-8")
            depends = next(line for line in text.splitlines() if line.lstrip().startswith("DEPENDS:="))
            self.assertIn("+libatomic", depends, name)


class Missing(unittest.TestCase):
    # Tests [@ANCHOR: wrt_repo:missing]
    def test_reports_packages_without_a_built_file(self):
        with tempfile.TemporaryDirectory() as d:
            (pathlib.Path(d) / "hams-node-0.1.0-r1.apk").write_text("x")
            (pathlib.Path(d) / "hams-node-fw_0.1.0-r1_all.ipk").write_text("x")
            self.assertEqual(br.missing(d, ["hams-node", "hams-node-fw", "luci-app-hams-node"]), ["luci-app-hams-node"])


class Plan(unittest.TestCase):
    # Tests [@ANCHOR: wrt_repo:plan]
    def test_new_release_or_changed_sources_trigger_a_build_without_a_human(self):
        rels = {"24.10": "24.10.7", "25.12": "25.12.6"}
        state = {"openwrt": {"24.10": {"release": "24.10.7", "tree": "t"}, "25.12": {"release": "25.12.5", "tree": "t"}},
                 "aredn": {"4.26.10.0/x86-64": {"tree": "t"}}}
        wrt, aredn = br.plan(state, rels, "t", ["4.26.10.0", "4.27.0.0"])
        self.assertEqual(wrt, ["25.12"])  # service release 25.12.6 is new
        self.assertNotIn(("4.26.10.0", "x86-64"), aredn)
        self.assertIn(("4.26.10.0", "ath79-generic"), aredn)
        self.assertEqual([t for r, t in aredn if r == "4.27.0.0"], list(br.AREDN_TARGETS))  # new AREDN release: all targets
        wrt, aredn = br.plan(state, rels, "changed", ["4.26.10.0"])
        self.assertEqual(wrt, ["24.10", "25.12"])  # a merge touching the packages rebuilds everything
        self.assertEqual(len(aredn), len(br.AREDN_TARGETS))

    # Tests [@ANCHOR: wrt_repo:newest_aredn]
    def test_only_the_newest_aredn_releases_are_kept(self):
        rels = ["4.24.6.0", "4.25.1.0", "4.26.1.0", "4.26.10.0"]
        self.assertEqual(br.newest_aredn(rels, 3), rels[1:])
        self.assertEqual(br.newest_aredn(rels, 9), rels)
        self.assertEqual(br.newest_aredn(rels, 0), [])

    # Tests [@ANCHOR: wrt_repo:tree_id]
    def test_tree_id_changes_with_content(self):
        with tempfile.TemporaryDirectory() as d:
            (pathlib.Path(d) / "a").write_text("1")
            a = br.tree_id(d)
            (pathlib.Path(d) / "a").write_text("2")
            self.assertNotEqual(a, br.tree_id(d))

    # Tests [@ANCHOR: wrt_repo:tree_id]
    def test_tree_id_changes_when_a_compiled_daemon_changes(self):
        with tempfile.TemporaryDirectory() as d:
            openwrt = pathlib.Path(d) / "openwrt"
            openwrt.mkdir()
            crate = pathlib.Path(d) / "daemons" / "ham_proxy"
            (crate / "target").mkdir(parents=True)
            (crate / "lib.rs").write_text("1")
            a = br.tree_id(str(openwrt))
            (crate / "target" / "out").write_text("build output")
            self.assertEqual(a, br.tree_id(str(openwrt)))
            (crate / "lib.rs").write_text("2")
            self.assertNotEqual(a, br.tree_id(str(openwrt)))

    # Tests [@ANCHOR: wrt_repo:tree_id]
    def test_every_crate_a_package_compiles_is_hashed(self):
        openwrt = pathlib.Path(__file__).resolve().parents[2]
        used = set()
        for mk in list(openwrt.glob("*/Makefile")) + list(openwrt.glob("*/pkg/*.mk")):
            used.update(re.findall(r"\$\(HAMS_OPEN_TREE\)/daemons/([\w-]+)", mk.read_text(encoding="utf-8")))
        used.update(("hams_flow_inspect", "hams_rf_tap"))  # build_static compiles them, not a makefile
        for crate in list(used):
            manifest = openwrt.parent / "daemons" / crate / "Cargo.toml"
            used.update(re.findall(r'path *= *"\.\./([\w-]+)"', manifest.read_text(encoding="utf-8")))
        self.assertLessEqual(used, set(br.DAEMON_SOURCES))


@unittest.skipUnless(tools_dir(), "needs an unpacked OpenWrt SDK for apk and usign")
class Publish(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.root = pathlib.Path(t.name)
        sdk = tools_dir()
        self.tools = self.root / "tools"
        br.copy_tools(str(sdk), str(self.tools))
        self.apk_key = self.root / "k.pem"
        subprocess.run(["openssl", "ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", str(self.apk_key)], check=True)
        self.us = self.root / "u.sec"
        subprocess.run([str(self.tools / "bin/usign"), "-G", "-c", "t", "-s", str(self.us), "-p", str(self.us) + ".pub"], check=True)

    # Tests [@ANCHOR: wrt_repo:coverage]
    # Tests [@ANCHOR: wrt_repo:publish_feed]
    # Tests [@ANCHOR: wrt_repo:copy_tools]
    def test_apk_feed_is_signed_and_covered(self):
        built = self.root / "built"
        src = self.root / "src/usr/bin"
        src.mkdir(parents=True)
        (src / "x").write_text("#!/bin/sh\n")
        built.mkdir()
        subprocess.run([str(self.tools / "bin/apk"), "mkpkg", "--info", "name:hams-t", "--info", "version:1-r1", "--info", "arch:noarch",
                        "--info", "description:t", "--info", "license:GPL-2.0-or-later", "--files", str(self.root / "src"),
                        "--output", str(built / "hams-t-1-r1.apk")], check=True, capture_output=True)
        out = self.root / "out"
        br.publish_feed("apk", str(built), str(out / "openwrt/25.12/x86_64"), str(self.tools), str(self.apk_key), str(self.us))
        cov = br.coverage(str(out))
        self.assertEqual(cov["openwrt/25.12/x86_64"], {"packages": ["hams-t-1-r1.apk"], "indexed": True})

    # Tests [@ANCHOR: wrt_repo:ipk_index]
    def test_ipk_feed_has_a_signature_that_usign_verifies(self):
        built = self.root / "built"
        built.mkdir()
        # a minimal ipk: ar of debian-binary, control.tar.gz, data.tar.gz
        w = self.root / "w"
        (w / "c").mkdir(parents=True)
        (w / "d").mkdir()
        (w / "c/control").write_text("Package: hams-t\nVersion: 1-1\nArchitecture: all\nDescription: t\n")
        (w / "debian-binary").write_text("2.0\n")
        subprocess.run(["tar", "czf", "control.tar.gz", "-C", "c", "."], cwd=w, check=True)
        subprocess.run(["tar", "czf", "data.tar.gz", "-C", "d", "."], cwd=w, check=True)
        subprocess.run(["tar", "czf", str(built / "hams-t_1-1_all.ipk"), "./debian-binary", "./control.tar.gz", "./data.tar.gz"], cwd=w, check=True)
        out = self.root / "o24"
        br.publish_feed("ipk", str(built), str(out), str(self.tools), str(self.apk_key), str(self.us))
        self.assertIn(b"Package: hams-t", (out / "Packages").read_bytes())
        ok = subprocess.run([str(self.tools / "bin/usign"), "-V", "-m", str(out / "Packages"), "-p", str(self.us) + ".pub",
                             "-x", str(out / "Packages.sig")], capture_output=True)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        (out / "Packages").write_bytes((out / "Packages").read_bytes() + b"x")
        bad = subprocess.run([str(self.tools / "bin/usign"), "-V", "-m", str(out / "Packages"), "-p", str(self.us) + ".pub",
                              "-x", str(out / "Packages.sig")], capture_output=True)
        self.assertNotEqual(bad.returncode, 0)


if __name__ == "__main__":
    unittest.main()
