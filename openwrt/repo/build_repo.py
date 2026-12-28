#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Build the hams.com OpenWrt and AREDN package repositories (see README.md). Nothing is uploaded; the output
directory is what the web server serves.
usage: build_repo.py --src HAMS_OPEN_TREE --out OUTDIR --work WORKDIR --apk-key PEM --usign-key SEC [--no-aredn] [--force]"""
import argparse
import fcntl
import glob
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import tarfile
import sys
import urllib.request

OPENWRT = "https://downloads.openwrt.org/releases/"
AREDN = "https://downloads.arednmesh.org/releases/"
# AREDN targets build_aredn_jool.sh supports (its header lists the same names)
AREDN_TARGETS = ("x86-64", "ath79-generic", "ath79-mikrotik", "ath79-nand", "ipq40xx-generic", "ipq40xx-mikrotik",
                 "mediatek-filogic", "ramips-mt7621", "ramips-mt76x8")
SERIES_KEPT = 2  # the newest stable series plus the previous one
AREDN_MIN_FREE_GB = 80
# the crates under daemons/ that the package makefiles compile, with their path dependencies
DAEMON_SOURCES = ("ham_proxy", "hams_flow_inspect", "hams_net_bcast", "hams_net_core", "hams_rf_tap")
# The hams-node subpackages that carry a static Rust binary: {package: (daemons/ crate, makefile variable for its dist, for its target)}.
STATIC_BINARIES = {"hams-flow-inspect": ("hams_flow_inspect", "HAMS_FLOW_INSPECT_DIST", "HFI_TRIPLE"),
                   "hams-rf-tap": ("hams_rf_tap", "HAMS_RF_TAP_DIST", "HRT_TRIPLE")}
HERE = os.path.dirname(os.path.abspath(__file__))
OPENWRT_DIR = os.path.dirname(HERE)


# [@ANCHOR: wrt_repo:fetch]
def fetch(url, binary=False):
    with urllib.request.urlopen(url, timeout=120) as r:
        data = r.read()
    return data if binary else data.decode("utf-8", "replace")


# [@ANCHOR: wrt_repo:hrefs]
def hrefs(html):
    """Relative links of an Apache/nginx directory listing."""
    return [h for h in re.findall(r'href="([^"?#/][^"]*)"', html) if not h.startswith(("http", ".."))]


# [@ANCHOR: wrt_repo:vkey]
def vkey(v):
    return tuple(int(x) for x in v.split("."))


# [@ANCHOR: wrt_repo:current_releases]
def current_releases(index_html):
    """Newest service release of each of the SERIES_KEPT newest stable series; release candidates are ignored."""
    rels = sorted({h.rstrip("/") for h in hrefs(index_html) if re.fullmatch(r"\d+\.\d+\.\d+/", h)}, key=vkey)
    latest = {}
    for r in rels:
        latest[r.rsplit(".", 1)[0]] = r
    series = sorted(latest, key=vkey)[-SERIES_KEPT:]
    return {s: latest[s] for s in series}


# [@ANCHOR: wrt_repo:package_format]
def package_format(release):
    """apk from OpenWrt 25.12, ipk (opkg) before."""
    return "apk" if vkey(release)[0] >= 25 else "ipk"


# [@ANCHOR: wrt_repo:aredn_releases]
def aredn_releases(fetch_fn=None):
    """Every AREDN release directory (releases/<major>/<minor>/<release>/), oldest first."""
    fetch_fn = fetch_fn or fetch
    found = []
    for major in hrefs(fetch_fn(AREDN)):
        if not re.fullmatch(r"\d+/", major):
            continue
        for minor in hrefs(fetch_fn(AREDN + major)):
            if not re.fullmatch(r"\d+/", minor):
                continue
            found += [h.rstrip("/") for h in hrefs(fetch_fn(AREDN + major + minor)) if re.fullmatch(r"\d+\.\d+\.\d+\.\d+/", h)]
    return sorted(found, key=vkey)


# [@ANCHOR: wrt_repo:newest_aredn]
def newest_aredn(releases, n):
    """The newest N of the sorted AREDN release list: older releases are not built, so a first run does not try every release ever published."""
    return releases[-n:] if n > 0 else []


# [@ANCHOR: wrt_repo:tree_id]
def tree_id(src):
    """Hash of the gateway package sources, SRC (openwrt/) and the daemons it compiles: a change here means a rebuild."""
    h = hashlib.sha256()
    repo = os.path.dirname(os.path.abspath(src))
    for top in [os.path.abspath(src)] + [os.path.join(repo, "daemons", d) for d in DAEMON_SOURCES]:
        for root, dirs, files in os.walk(top):
            dirs[:] = sorted(d for d in dirs if d not in ("tests", ".git", "repo", "image", "feed", "fuzz", "target"))
            for f in sorted(files):
                p = os.path.join(root, f)
                h.update(os.path.relpath(p, repo).encode())
                with open(p, "rb") as fh:
                    h.update(fh.read())
    return h.hexdigest()


# [@ANCHOR: wrt_repo:packages]
def package_names(openwrt_dir):
    """(built, skipped): arch-independent packages (PKGARCH:=all) are built once per release; the rest need a per-arch build."""
    built, skipped = [], {}
    for top in sorted(os.listdir(openwrt_dir)):
        d = os.path.join(openwrt_dir, top)
        mk = os.path.join(d, "Makefile")
        if not os.path.isfile(mk) or top in ("image", "feed", "aredn-jool"):
            continue
        pkgs = os.path.join(d, "pkg")
        files = [os.path.join(pkgs, f) for f in sorted(os.listdir(pkgs)) if f.endswith(".mk")] if os.path.isdir(pkgs) else [mk]
        for f in files:
            name = top if f == mk else os.path.basename(f)[:-3]
            if "PKGARCH:=all" in pathlib.Path(f).read_text(encoding="utf-8"):
                built.append(name)
            else:
                skipped[name] = "compiled per architecture: built per architecture by build_arch_packages (see compiled_packages)"
    return built, skipped


# [@ANCHOR: wrt_repo:run]
def run(cmd, **kw):
    r = subprocess.run(cmd, text=True, **kw)
    if r.returncode:
        raise RuntimeError("%s failed (%d)" % (cmd[0] if isinstance(cmd, list) else cmd, r.returncode))
    return r


# [@ANCHOR: wrt_repo:get_sdk]
def get_sdk(release, target, work, src):
    """Download and check the SDK of RELEASE for TARGET ("x86/64"), unpack it into WORK and link the hams feed; return its directory."""
    base = "%s%s/targets/%s/" % (OPENWRT, release, target)
    sdk_file = next(h for h in hrefs(fetch(base)) if h.startswith("openwrt-sdk-") and h.endswith(".tar.zst"))
    sums = fetch(base + "sha256sums")
    want = next(l.split()[0] for l in sums.splitlines() if l.rstrip().endswith("*" + sdk_file))
    tarball = os.path.join(work, sdk_file)
    with open(tarball, "wb") as fh:
        fh.write(fetch(base + sdk_file, binary=True))
    got = hashlib.sha256(pathlib.Path(tarball).read_bytes()).hexdigest()
    if got != want:
        raise RuntimeError("SDK checksum mismatch for %s" % sdk_file)
    run(["tar", "--zstd", "-xf", tarball, "-C", work])
    os.unlink(tarball)
    sdk = os.path.join(work, sdk_file[: -len(".tar.zst")])
    with open(os.path.join(sdk, "feeds.conf"), "w") as fh:
        fh.write(pathlib.Path(sdk, "feeds.conf.default").read_text())
        fh.write("src-link hams %s\n" % os.path.abspath(src))
    run(["./scripts/feeds", "update", "-a"], cwd=sdk, stdout=subprocess.DEVNULL)
    run(["./scripts/feeds", "install", "-a", "-p", "hams"], cwd=sdk, stdout=subprocess.DEVNULL)
    run(["./scripts/feeds", "install", "luci-base"], cwd=sdk, stdout=subprocess.DEVNULL)  # luci-app-hams-node depends on it; without it defconfig drops that package
    return sdk


# [@ANCHOR: wrt_repo:build_sdk]
def build_openwrt_packages(release, src, work, names, jobs):
    """Download and check the x86-64 SDK of RELEASE, build the arch-independent packages, keep its static apk and usign in WORK/../tools; return the directory with the built packages."""
    sdk = get_sdk(release, "x86/64", work, src)
    with open(os.path.join(sdk, ".config"), "w") as fh:
        fh.write("".join("CONFIG_PACKAGE_%s=m\n" % n for n in names))
    run(["make", "defconfig"], cwd=sdk, stdout=subprocess.DEVNULL)
    tops = sorted({n for n in names if os.path.isdir(os.path.join(src, "openwrt", n))} | {"hams-node"})
    # The architecture-dependent subpackages of hams-node (hams-gateway depends on one) are compiled along with it, and their install wants
    # the binary. A placeholder satisfies it: they are not in NAMES, so they are never copied out of the SDK.
    stubs = []
    for crate, variable, _triple in STATIC_BINARIES.values():
        stub = os.path.join(work, "stub-" + crate, "x86_64-unknown-linux-musl")
        os.makedirs(stub)
        pathlib.Path(stub, crate).write_bytes(b"")
        stubs.append("%s=%s" % (variable, os.path.dirname(stub)))
    run(["make", "-j%d" % jobs] + stubs + ["package/%s/compile" % t for t in tops], cwd=sdk)
    out = os.path.join(work, "built")
    os.makedirs(out)
    ext = "." + package_format(release)
    for root, _d, files in os.walk(os.path.join(sdk, "bin", "packages")):
        for f in files:
            if f.endswith(ext) and root.endswith("hams") and any(re.match(re.escape(n) + r"[-_]\d", f) for n in names):
                shutil.copy(os.path.join(root, f), out)
    tools = os.path.join(os.path.dirname(work), "tools")
    os.makedirs(tools, exist_ok=True)
    copy_tools(sdk, tools)
    return out


# [@ANCHOR: wrt_repo:compiled_packages]
def compiled_packages(openwrt_dir):
    """{top directory: [package names]} of the packages that are compiled per architecture (no PKGARCH:=all), e.g. hams-ssh -> hams-dropbear."""
    found = {}
    for top in sorted(os.listdir(openwrt_dir)):
        mk = os.path.join(openwrt_dir, top, "Makefile")
        if not os.path.isfile(mk) or top in ("image", "feed", "aredn-jool", "hams-node") or os.path.isdir(os.path.join(openwrt_dir, top, "pkg")):
            continue
        text = pathlib.Path(mk).read_text(encoding="utf-8")
        if "PKGARCH:=all" not in text:
            found[top] = re.findall(r"^define Package/([\w.+-]+)$", text, re.M)
    static = [n for n in STATIC_BINARIES if os.path.isfile(os.path.join(openwrt_dir, "hams-node/pkg/%s.mk" % n))]
    if static:
        found["hams-node"] = static  # the architecture-dependent subpackages of the otherwise arch-independent hams-node tree
    return found


# [@ANCHOR: wrt_repo:rust_triple]
def rust_triple(arch):
    """Rust musl target of an OpenWrt package architecture, or None when Rust has none (a Rust package is then reported missing for that arch)."""
    if arch.startswith("aarch64"):
        return "aarch64-unknown-linux-musl"
    if arch == "x86_64":
        return "x86_64-unknown-linux-musl"
    if arch == "i386_pentium4":
        return "i686-unknown-linux-musl"
    if arch.startswith("i386"):
        return "i586-unknown-linux-musl"
    if arch.startswith("armeb"):
        return None
    if arch.startswith("arm_cortex"):
        return "armv7-unknown-linux-musleabihf" if ("vfp" in arch or "neon" in arch) else "armv7-unknown-linux-musleabi"
    if arch == "arm_arm1176jzf-s_vfp":
        return "arm-unknown-linux-musleabihf"
    if arch.startswith("arm_"):
        return "armv5te-unknown-linux-musleabi"
    if arch in ("powerpc_8540", "powerpc_8548"):  # e500 cores have no FPU and the SDK's GCC (no -mspe since GCC 9) builds soft-float; Rust's powerpc targets are hard-float or SPE
        return None
    for prefix, triple in (("mips64el", "mips64el-unknown-linux-muslabi64"), ("mips64", "mips64-unknown-linux-muslabi64"),
                           ("mipsel", "mipsel-unknown-linux-musl"), ("mips", "mips-unknown-linux-musl"),
                           ("powerpc64", "powerpc64-unknown-linux-musl"), ("powerpc", "powerpc-unknown-linux-musl"),
                           ("riscv64", "riscv64gc-unknown-linux-musl"), ("loongarch64", "loongarch64-unknown-linux-musl")):
        if arch.startswith(prefix):
            return triple
    return None


# [@ANCHOR: wrt_repo:system_openssl]
def system_openssl(triple):
    """True when the openssl-src crate cannot build OpenSSL for TRIPLE (none of the 32-bit powerpc musl targets are in its table), so ham-proxy and hams-node-linkstate link the SDK's own OpenSSL instead."""
    return triple is not None and triple.startswith("powerpc-")


# [@ANCHOR: wrt_repo:rust_ready]
def rust_ready(triple):
    """Make the Rust standard library of TRIPLE available; return "" when a prebuilt one was installed, "1" when it must be built from source
    (nightly -Z build-std, for the tier 3 targets), as the packages' RUST_BUILD_STD variable wants it."""
    listed = subprocess.run(["rustc", "--print", "target-list"], text=True, capture_output=True).stdout.split()
    if triple in listed and subprocess.run(["rustup", "target", "add", triple], capture_output=True).returncode == 0:
        return ""
    run(["rustup", "toolchain", "install", "nightly", "--profile", "minimal", "--component", "rust-src"], stdout=subprocess.DEVNULL)
    return "1"


# [@ANCHOR: wrt_repo:build_static]
def build_static(src, sdk, triple, std, dist, crate):
    """Cross-build the static daemons/CRATE for TRIPLE into DIST/<triple>/ (the layout its package reads, as
    daemons/CRATE/tools/cross_build.sh): rust-lld for the targets with a prebuilt std, the SDK's gcc for the -Z build-std ones."""
    env = dict(os.environ)
    var = "CARGO_TARGET_%s_LINKER" % triple.upper().replace("-", "_")
    if std:
        gccs = sorted(glob.glob(os.path.join(sdk, "staging_dir/toolchain-*/bin/*-openwrt-linux-musl*-gcc")))
        if not gccs:
            raise RuntimeError("the SDK has no musl gcc")
        gcc = gccs[0]
        env[var] = gcc
        env["STAGING_DIR"] = os.path.join(sdk, "staging_dir")
        cmd = ["cargo", "+nightly", "build", "-Z", "build-std=std,panic_abort"]
    else:
        env[var] = "rust-lld"
        env["RUSTFLAGS"] = "-C linker-flavor=ld.lld -C link-self-contained=yes -C target-feature=+crt-static"  # riscv64 and loongarch64 musl are not static by default and then want libgcc_s
        cmd = ["cargo", "build"]
    tdir = os.path.join(dist, "target")
    run(cmd + ["--release", "--locked", "--target", triple, "--target-dir", tdir], cwd=os.path.join(src, "daemons", crate), env=env)
    os.makedirs(os.path.join(dist, triple), exist_ok=True)
    shutil.copy(os.path.join(tdir, triple, "release", crate), os.path.join(dist, triple))


# [@ANCHOR: wrt_repo:arch_targets]
def arch_targets(targets_json):
    """{package architecture: [target/subtarget, ...]} from OpenWrt's .targets.json (the targets whose SDK can build for that architecture)."""
    out = {}
    for target, arch in sorted(json.loads(targets_json).items()):
        out.setdefault(arch, []).append(target)
    return out


# [@ANCHOR: wrt_repo:build_arch]
def build_arch_packages(release, arch, targets, src, work, compiled, jobs, dl):
    """Build the per-architecture packages for one OpenWrt package architecture with the SDK of one of its TARGETS; return (directory with the
    built files, {package: reason} for those not built). The SDK build tree is removed at the end."""
    sdk = None
    for t in targets:
        try:
            sdk = get_sdk(release, t, work, src)
            break
        except (OSError, RuntimeError, StopIteration):
            shutil.rmtree(work, ignore_errors=True)
            os.makedirs(work)
    out = os.path.join(work, "built")
    os.makedirs(out, exist_ok=True)
    if sdk is None:
        return out, {n: "no SDK for architecture %s" % arch for names in compiled.values() for n in names}
    triple = rust_triple(arch)
    rust = {"ham-proxy", "hams-node-hosts", "hams-node-linkstate", "hams-hub-operator"}
    reasons = {}
    with open(os.path.join(sdk, ".config"), "w") as fh:
        fh.write("".join("CONFIG_PACKAGE_%s=m\n" % n for names in compiled.values() for n in names))
        fh.write('CONFIG_DOWNLOAD_FOLDER="%s"\n' % dl)
    run(["make", "defconfig"], cwd=sdk, stdout=subprocess.DEVNULL)
    run(["make", "-j%d" % jobs, "package/toolchain/compile"], cwd=sdk, stdout=subprocess.DEVNULL)  # the libc and libgcc packages the others' library check needs
    std = None
    ext = "." + package_format(release)
    shipped = {n for names in compiled.values() for n in names}
    for top, names in compiled.items():
        if top == "hams-node":
            # One make of the hams-node makefile installs every subpackage, so it is given every binary at once. One that does not
            # build gets a placeholder, so the others still package; its own package is then not shipped.
            args = ["make", "-r", "-C", os.path.join(sdk, "package/feeds/hams", top), "TOPDIR=" + sdk, "INCLUDE_DIR=" + sdk + "/include",
                    "SCRIPT_DIR=" + sdk + "/scripts", "BUILD_SUBDIR=package/feeds/hams/" + top, "compile", "-j%d" % jobs,
                    "HAMS_OPEN_TREE=" + os.path.abspath(src)]
            if triple is None:
                reasons.update({n: "Rust has no musl target for %s" % arch for n in names})
                continue
            for n in names:
                crate, variable, triple_variable = STATIC_BINARIES[n]
                dist = os.path.join(work, "dist-" + crate)
                try:
                    std = rust_ready(triple) if std is None else std
                    build_static(src, sdk, triple, std, dist, crate)
                except RuntimeError as e:
                    reasons[n] = str(e)
                    shipped.discard(n)
                    os.makedirs(os.path.join(dist, triple), exist_ok=True)
                    pathlib.Path(dist, triple, crate).write_bytes(b"")
                args += ["%s=%s" % (variable, dist), "%s=%s" % (triple_variable, triple)]
            if shipped.intersection(names):
                try:
                    run(args, cwd=sdk)
                except RuntimeError as e:
                    reasons.update({n: str(e) for n in names if n in shipped})
            continue
        for n in names:
            # The package's own makefile, not `make package/X/compile`: that first builds the whole dependency tree, and hams-node (a runtime
            # dependency of hams-node-hosts) pulls in Jool, BIRD and nginx. The SDK's toolchain is already prepared.
            args = ["make", "-r", "-C", os.path.join(sdk, "package/feeds/hams", top), "TOPDIR=" + sdk, "INCLUDE_DIR=" + sdk + "/include",
                    "SCRIPT_DIR=" + sdk + "/scripts", "BUILD_SUBDIR=package/feeds/hams/" + top, "compile", "-j%d" % jobs,
                    "HAMS_OPEN_TREE=" + os.path.abspath(src)]
            if top in rust:
                if triple is None:
                    reasons[n] = "Rust has no musl target for %s" % arch
                    continue
                try:
                    std = rust_ready(triple) if std is None else std
                except RuntimeError as e:
                    reasons[n] = str(e)
                    continue
                args += ["RUST_TARGET=" + triple, "RUST_BUILD_STD=" + std]
                if n != "hams-node-hosts" and system_openssl(triple):
                    run(["make", "-j%d" % jobs, "package/openssl/compile"], cwd=sdk)
                    args.append("OPENSSL_DIR=" + glob.glob(os.path.join(sdk, "staging_dir/target-*/usr"))[0])
            try:
                run(args, cwd=sdk)
            except RuntimeError as e:
                reasons[n] = str(e)
    for root, _d, files in os.walk(os.path.join(sdk, "bin", "packages")):
        for f in files:
            if f.endswith(ext) and root.endswith("hams") and any(re.match(re.escape(n) + r"[-_]\d", f) for n in shipped):
                shutil.copy(os.path.join(root, f), out)
    shutil.rmtree(sdk, ignore_errors=True)
    return out, reasons


# [@ANCHOR: wrt_repo:copy_tools]
def copy_tools(sdk, tools):
    """The SDK's apk and usign are wrapper scripts around the SDK's own loader and libraries: copy those too."""
    host = os.path.join(sdk, "staging_dir/host")
    shutil.rmtree(tools, ignore_errors=True)
    os.makedirs(os.path.join(tools, "bin"))
    os.makedirs(os.path.join(tools, "lib"))
    for f in ("apk", ".apk.bin", "usign", ".usign.bin"):  # 24.10 SDKs have no apk
        if os.path.exists(os.path.join(host, "bin", f)):
            shutil.copy2(os.path.join(host, "bin", f), os.path.join(tools, "bin"))
    for f in os.listdir(os.path.join(host, "lib")):
        p = os.path.join(host, "lib", f)
        if os.path.isfile(p) and (".so" in f):
            shutil.copy2(p, os.path.join(tools, "lib"), follow_symlinks=False)


# [@ANCHOR: wrt_repo:ipk_index]
def ipk_index(directory):
    """The opkg Packages text: each ipk's control file plus Filename, Size and SHA256sum (what ipkg-make-index.sh writes)."""
    out = []
    for f in sorted(os.listdir(directory)):
        if not f.endswith(".ipk"):
            continue
        p = os.path.join(directory, f)
        data = pathlib.Path(p).read_bytes()
        with tarfile.open(p, "r:gz") as outer:
            ctl = tarfile.open(fileobj=outer.extractfile("./control.tar.gz"), mode="r:gz")
            control = ctl.extractfile("./control").read().decode().rstrip("\n")
        out.append("%s\nFilename: %s\nSize: %d\nSHA256sum: %s\n" % (control, f, len(data), hashlib.sha256(data).hexdigest()))
    return "\n".join(out)


# [@ANCHOR: wrt_repo:publish_feed]
def publish_feed(fmt, built, dest, tools, apk_key, usign_key):
    """Index and sign one feed directory: packages.adb (apk) or Packages, Packages.gz, Packages.sig (opkg usign)."""
    os.makedirs(dest, exist_ok=True)
    if fmt == "apk":
        env = dict(os.environ, APK=os.path.join(tools, "bin/apk"))
        run(["sh", os.path.join(OPENWRT_DIR, "feed/build_feed.sh"), "-k", apk_key, "-o", dest, built], env=env)
        return
    for f in os.listdir(built):
        shutil.copy(os.path.join(built, f), dest)
    with open(os.path.join(dest, "Packages"), "w") as fh:
        fh.write(ipk_index(dest))
    with open(os.path.join(dest, "Packages"), "rb") as fh, open(os.path.join(dest, "Packages.gz"), "wb") as gz:
        run(["gzip", "-9nc"], stdin=fh, stdout=gz)
    run([os.path.join(tools, "bin/usign"), "-S", "-m", os.path.join(dest, "Packages"), "-s", usign_key,
         "-x", os.path.join(dest, "Packages.sig")])


# [@ANCHOR: wrt_repo:missing]
def missing(built, names):
    """Wanted packages with no file in the built directory: reported, never silently dropped."""
    files = os.listdir(built)
    return sorted(n for n in names if not any(re.match(re.escape(n) + r"[-_]\d", f) for f in files))


# [@ANCHOR: wrt_repo:plan]
def plan(state, releases, tree, aredn_rels, force=False):
    """What a run must build: OpenWrt series whose release or package sources changed, AREDN release x target not yet tried at this source."""
    todo_wrt = [s for s, r in releases.items()
                if force or state.get("openwrt", {}).get(s) != {"release": r, "tree": tree}]
    todo_aredn = [(r, t) for r in aredn_rels for t in AREDN_TARGETS
                  if force or state.get("aredn", {}).get("%s/%s" % (r, t), {}).get("tree") != tree]
    return todo_wrt, todo_aredn


# [@ANCHOR: wrt_repo:free_gb]
def free_gb(path):
    st = os.statvfs(path)
    return st.f_bavail * st.f_frsize / 1e9


# [@ANCHOR: wrt_repo:write_json]
def write_json(path, data):
    with open(path + ".tmp", "w") as fh:
        json.dump(data, fh, indent=1, sort_keys=True)
    os.replace(path + ".tmp", path)


# [@ANCHOR: wrt_repo:coverage]
def coverage(out):
    """Every feed directory of the output with its package files, for index.json; a directory without an index is listed as incomplete."""
    cov = {}
    for kind in ("openwrt", "aredn"):
        root = os.path.join(out, kind)
        for rel in sorted(os.listdir(root)) if os.path.isdir(root) else []:
            for arch in sorted(os.listdir(os.path.join(root, rel))):
                d = os.path.join(root, rel, arch)
                files = sorted(f for f in os.listdir(d) if f.endswith((".apk", ".ipk")))
                indexed = os.path.exists(os.path.join(d, "packages.adb")) or os.path.exists(os.path.join(d, "Packages.sig"))
                cov["%s/%s/%s" % (kind, rel, arch)] = {"packages": files, "indexed": indexed}
    return cov


# [@ANCHOR: wrt_repo:main]
def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True, help="hams_open checkout")
    ap.add_argument("--out", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--apk-key", required=True, help="EC prime256v1 PEM (outside any repository)")
    ap.add_argument("--usign-key", required=True, help="usign secret key; the public key is the same name + .pub")
    ap.add_argument("--no-aredn", action="store_true")
    ap.add_argument("--aredn-newest", type=int, default=3, help="build only the newest N AREDN releases (default 3)")
    ap.add_argument("--force", action="store_true")
    ap.add_argument("-j", "--jobs", type=int, default=8)
    a = ap.parse_args(argv)
    os.makedirs(a.out, exist_ok=True)
    os.makedirs(a.work, exist_ok=True)
    lock = open(os.path.join(a.work, "lock"), "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        print("another build is running")
        return 0
    state_path = os.path.join(a.out, "state.json")
    state = json.loads(pathlib.Path(state_path).read_text()) if os.path.exists(state_path) else {}
    openwrt_dir = os.path.join(a.src, "openwrt")
    tree = tree_id(openwrt_dir)
    releases = current_releases(fetch(OPENWRT))
    areds, aredn_err = [], None
    if not a.no_aredn:
        try:
            areds = newest_aredn(aredn_releases(), a.aredn_newest)
        except OSError as e:  # AREDN's site being down must not stop the OpenWrt feeds
            aredn_err = "AREDN release listing not readable: %s" % e
    todo_wrt, todo_aredn = plan(state, releases, tree, areds, a.force)
    names, skipped = package_names(openwrt_dir)
    tools = os.path.join(a.work, "tools")
    keys = os.path.join(a.out, "keys")
    os.makedirs(keys, exist_ok=True)
    shutil.copy(a.usign_key + ".pub", keys + "/hams-feed-usign.pub")
    with open(keys + "/hams-feed-apk.pem", "w") as fh:
        run(["openssl", "ec", "-in", a.apk_key, "-pubout"], stdout=fh, stderr=subprocess.DEVNULL)
    for series in todo_wrt:
        rel = releases[series]
        work = os.path.join(a.work, "sdk-" + rel)
        shutil.rmtree(work, ignore_errors=True)
        os.makedirs(work)
        try:
            built = build_openwrt_packages(rel, a.src, work, names, a.jobs)
            fmt = package_format(rel)
            # Built beside the served directory and swapped in only when every architecture is done: a run that is
            # killed or fails part way leaves the old series as it was, never a partial one for the upload.
            sdir = os.path.join(a.work, "staging-" + series)
            shutil.rmtree(sdir, ignore_errors=True)
            publish_feed(fmt, built, os.path.join(sdir, "all"), tools, a.apk_key, a.usign_key)
            archs = [h.rstrip("/") for h in hrefs(fetch("%s%s/packages/" % (OPENWRT, rel))) if h.endswith("/")]
            arch_missing = {}
            targets = arch_targets(fetch("%s%s/.targets.json" % (OPENWRT, rel)))
            compiled = compiled_packages(openwrt_dir)
            dl = os.path.join(a.work, "dl")
            os.makedirs(dl, exist_ok=True)
            for arch in archs:
                files = os.path.join(work, "arch-" + arch)  # the arch-independent packages plus this architecture's own
                shutil.copytree(built, files)
                awork = os.path.join(work, "sdk-" + arch)
                os.makedirs(awork)
                try:
                    own, why = build_arch_packages(rel, arch, targets.get(arch, []), a.src, awork, compiled, a.jobs, dl)
                    for f in os.listdir(own):
                        shutil.copy(os.path.join(own, f), files)
                    arch_missing[arch] = {**why, **{n: "no file built" for n in missing(files, [n for ns in compiled.values() for n in ns]) if n not in why}}
                except (RuntimeError, OSError) as e:  # one architecture failing must not stop the others
                    arch_missing[arch] = {"all compiled packages": str(e)}
                shutil.rmtree(awork, ignore_errors=True)
                publish_feed(fmt, files, os.path.join(sdir, arch), tools, a.apk_key, a.usign_key)
                shutil.rmtree(files, ignore_errors=True)
            served = os.path.join(a.out, "openwrt", series)
            shutil.rmtree(served, ignore_errors=True)
            os.makedirs(os.path.dirname(served), exist_ok=True)
            shutil.move(sdir, served)
            state.setdefault("openwrt", {})[series] = {"release": rel, "tree": tree}
            state.setdefault("report", {})["openwrt/" + series] = {"release": rel, "format": fmt, "arches": archs, "skipped": skipped, "arch_missing": {k: v for k, v in arch_missing.items() if v},
                                                                  "missing": missing(built, names)}
        except (RuntimeError, OSError, StopIteration) as e:  # recorded in index.json; the next series still runs
            state.setdefault("report", {})["openwrt/" + series] = {"release": rel, "error": str(e)}
        shutil.rmtree(work, ignore_errors=True)
        write_json(state_path, state)
    apk_series = sorted((s for s in state.get("openwrt", {}) if package_format(s + ".0") == "apk"), key=vkey)
    for rel, target in todo_aredn:  # one build at a time; each needs 40-60 GB
        if free_gb(a.work) < AREDN_MIN_FREE_GB:
            state.setdefault("report", {})["aredn/%s/%s" % (rel, target)] = {"error": "less than %d GB free, not started" % AREDN_MIN_FREE_GB}
            continue
        work = os.path.join(a.work, "aredn")
        shutil.rmtree(work, ignore_errors=True)
        r = subprocess.run(["sh", os.path.join(OPENWRT_DIR, "aredn-jool/build_aredn_jool.sh"), "-t", target, "-r", rel,
                            "-w", os.path.join(work, "w"), "-o", os.path.join(work, "o"), "-j", str(a.jobs)],
                           text=True, capture_output=True)
        key = "%s/%s" % (rel, target)
        if r.returncode == 0 and os.path.exists(os.path.join(work, "o", target, "VERIFIED")):
            built = os.path.join(work, "o", target)
            if apk_series:  # hams-node is arch independent: take it from the newest apk series
                for f in os.listdir(os.path.join(a.out, "openwrt", apk_series[-1], "all")):
                    if f.endswith(".apk"):
                        shutil.copy(os.path.join(a.out, "openwrt", apk_series[-1], "all", f), built)
            dest = os.path.join(a.out, "aredn", rel, target)
            shutil.rmtree(dest, ignore_errors=True)
            publish_feed("apk", built, dest, tools, a.apk_key, a.usign_key)
            status = "ok"
        else:
            status = "refused (ABI check failed)" if r.returncode == 3 else "build failed (%d)" % r.returncode
        state.setdefault("aredn", {})[key] = {"tree": tree, "status": status}
        state.setdefault("report", {})["aredn/" + key] = {"status": status, "log_tail": (r.stderr or "")[-600:] if status != "ok" else ""}
        shutil.rmtree(work, ignore_errors=True)
        write_json(state_path, state)
    state.setdefault("report", {})["aredn"] = {"error": aredn_err} if aredn_err else {"releases": areds}
    state["coverage"] = coverage(a.out)
    write_json(state_path, state)
    write_json(os.path.join(a.out, "index.json"), {k: state.get(k, {}) for k in ("report", "coverage")})
    return 0


if __name__ == "__main__":
    sys.exit(main())
