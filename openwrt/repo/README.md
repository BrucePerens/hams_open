# hams.com OpenWrt and AREDN package repositories (build pipeline)

`build_repo.py` builds, signs and lays out the whole repository in one directory that the web server serves. Nothing is uploaded
by it. Run it from cron on the build host (hourly is fine; a run with nothing new exits in seconds):

    openwrt/repo/build_repo.py --src ~/hams_open --out /srv/hams-packages --work ~/wrt-work \
        --apk-key ~/.secrets/hams-feed-apk.pem --usign-key ~/.secrets/hams-feed-usign.sec

Keys: the apk key is an EC prime256v1 PEM, the opkg key a `usign` pair (`usign -G`; the public key is the secret's name plus `.pub`).
Both live outside any repository. The real pair is in `~/.secrets/hams-feed/` on the dev box (made 2026-12-05); only the public halves are committed, in `keys/` here (`build_repo.py` also writes them into the output). Tests use throwaway keys.

## Running it on a schedule

`run_build_repo.sh` is the hourly job: it keeps its own clone of hams_open main under `$HAMS_WRT_BASE` (default `~/agent_work/wrt-repo`),
runs `build_repo.py`, installs `wrt.sh` into the output and, if `HAMS_WRT_RSYNC` is set, rsyncs the output to the web host. It refuses
to run without both signing keys. It sets `RES_OPTIONS` (unless already set) so that a dead first nameserver does not push a name lookup past the 5 s that OpenWrt's downloader allows. Settings (all optional) go in `~/.config/hams-wrt-repo.env`; the variables are listed in the script header.
One-time setup on the build host: clone once to `$HAMS_WRT_BASE/src` (default `~/agent_work/wrt-repo/src`; the unit reads `HAMS_WRT_BASE` from the settings file), then

    mkdir -p ~/.config/systemd/user
    cp $HAMS_WRT_BASE/src/openwrt/repo/hams-wrt-repo.{service,timer} ~/.config/systemd/user/
    systemctl --user enable --now hams-wrt-repo.timer

A merge that touches `openwrt/` or a daemon the packages compile is picked up by the next hourly run (the source hash changes); a new OpenWrt or AREDN release is picked
up the same way.

## What a run does

1. Reads the releases directory of downloads.openwrt.org: the newest service release of each of the two newest stable series (release candidates
   ignored). A new release or series is picked up on the next run.
2. For a series whose release or whose package sources (`tree_id` over `openwrt/` and the compiled `daemons/` crates) differ from `state.json`: downloads that release's
   x86-64 SDK (sha256 checked), builds the packages, indexes and signs one feed per package architecture (`openwrt/<series>/<arch>/`,
   the architectures are the directories of `releases/<release>/packages/`), then deletes the SDK. A series is built in `WORK/staging-<series>` and replaces the served one only when complete. 25.12 and later: apk
   (`packages.adb`, signed with the apk key). Older: ipk (`Packages`, `Packages.gz`, `Packages.sig` signed with usign).
   Every package in `openwrt/` that is `PKGARCH:=all` (the whole of hams-node and its LuCI app) is built once per release and copied
   into every architecture directory. The packages compiled per architecture (`ham-proxy`, `hams-node-hosts`, `hams-node-linkstate`, `hams-hub-operator`, `hams-dropbear` from `hams-ssh`, `hams-flow-inspect`, `hams-rf-tap`)
   are built once per package architecture with that architecture's own SDK (a target from the release's `.targets.json`; the SDK
   tree is deleted after each architecture). Rust packages use the host cargo against the SDK's gcc, with the musl target of
   `rust_triple`; a target without a prebuilt std is built from source with nightly `-Z build-std`. A package that cannot be built for an
   architecture is listed under `arch_missing` with its reason in `index.json`; it is never silently dropped.
3. Reads the AREDN release directories (`downloads.arednmesh.org/releases/<major>/<minor>/<release>/`). For each release x target
   (the list in `AREDN_TARGETS`) not yet tried at the current sources: runs `../aredn-jool/build_aredn_jool.sh` one at a time (it needs
   40 to 60 GB and 1 to 3 hours; a run refuses to start with under 80 GB free) and deletes the build tree afterwards. A target whose
   kconfig or module-ABI check fails (exit 3) is recorded as `refused` in `index.json` and left out of the index, never published. A
   success is published as `aredn/<release>/<target>/` with the Jool apks plus the arch-independent hams-node apks of the newest apk
   series. AREDN nightlies (`snapshots/`) have no git tag, which `build_aredn_jool.sh` needs, so only tagged releases are built.
4. Writes `keys/hams-feed-apk.pem` and `keys/hams-feed-usign.pub`, and `index.json` (per release: format, architectures, skipped
   packages with reasons, per feed directory the package files and whether it is indexed, AREDN status per release x target).

Output layout (what `https://hams.com/...` serves; the hosting route is a separate change):

    keys/hams-feed-apk.pem  keys/hams-feed-usign.pub  index.json
    openwrt/<series>/<arch>/{packages.adb,*.apk}      (25.12 and later)
    openwrt/<series>/<arch>/{Packages,Packages.gz,Packages.sig,*.ipk}   (24.10)
    aredn/<release>/<target>/{packages.adb,*.apk}

If AREDN's release listing cannot be read, the OpenWrt feeds are still built and `index.json` says so under `report.aredn`.

One run takes the lock `WORK/lock`, so two runs never build at once.

## Functions

### `[@ANCHOR: wrt_repo:current_releases]` `current_releases`
The newest service release of each of the two newest stable OpenWrt series from the release index.

### `[@ANCHOR: wrt_repo:aredn_releases]` `aredn_releases`
Crawls the AREDN release directories into a sorted list of release names.

### `[@ANCHOR: wrt_repo:newest_aredn]` `newest_aredn`
Keeps the newest N AREDN releases (`--aredn-newest`, default 3; `HAMS_WRT_AREDN_NEWEST` in the run script).

### `[@ANCHOR: wrt_repo:packages]` `package_names`
Splits `openwrt/` packages into arch-independent (built) and per-arch compiled (skipped with a reason).

### `[@ANCHOR: wrt_repo:build_sdk]` `build_openwrt_packages`
Downloads and checks the SDK of a release, builds the arch-independent packages, keeps the SDK's apk and usign tools, returns the package directory.

### `[@ANCHOR: wrt_repo:get_sdk]` `get_sdk`
Downloads and sha256-checks the SDK of a release for one target, unpacks it and links the hams feed; returns the SDK directory.

### `[@ANCHOR: wrt_repo:compiled_packages]` `compiled_packages`
Lists the packages compiled per architecture, with their real package names (`hams-ssh` builds `hams-dropbear`).

### `[@ANCHOR: wrt_repo:rust_triple]` `rust_triple`
Maps an OpenWrt package architecture to its Rust musl target; `None` where Rust has none. The e500 cores (`powerpc_8540`, `powerpc_8548`) have no FPU and the SDK's GCC builds them soft-float (it has no `-mspe`), which no Rust target matches: `None`, so the Rust packages are reported missing there instead of shipping hard-float binaries that fault.

### `[@ANCHOR: wrt_repo:system_openssl]` `system_openssl`
True for the 32-bit powerpc targets, which the `openssl-src` crate cannot build OpenSSL for; `ham-proxy`, `hams-node-linkstate` and `hams-hub-operator` then link the SDK's OpenSSL (`OPENSSL_DIR`) instead of `--features vendored`.

### `[@ANCHOR: wrt_repo:rust_ready]` `rust_ready`
Installs the prebuilt standard library of a Rust target, or falls back to nightly `-Z build-std` for targets without one.

### `[@ANCHOR: wrt_repo:arch_targets]` `arch_targets`
Reads a release's `.targets.json` into the targets whose SDK builds for each package architecture.

### `[@ANCHOR: wrt_repo:build_static]` `build_static`
Cross-builds the static Rust binary of `hams-flow-inspect` or `hams-rf-tap` for a Rust target into `<dist>/<triple>/` (rust-lld, or the SDK's gcc with `-Z build-std` for the tier 3 targets), the layout the package reads.

### `[@ANCHOR: wrt_repo:build_arch]` `build_arch_packages`
Builds the per-architecture packages with one architecture's own SDK, using each package's own makefile so hams-node's tree is not built; returns the files and the reason for each package not built.

### `[@ANCHOR: wrt_repo:ipk_index]` `ipk_index`
Writes the opkg `Packages` text for a directory of ipks.

### `[@ANCHOR: wrt_repo:missing]` `missing`
Wanted packages the SDK build did not produce; they are listed under `missing` in `index.json` for the release.

### `[@ANCHOR: wrt_repo:plan]` `plan`
Decides which OpenWrt series and AREDN release x target need a build, from `state.json`, the current releases and the source hash.

### `[@ANCHOR: wrt_repo:coverage]` `coverage`
Lists every feed directory of the output with its packages and whether it has a signed index.

### `[@ANCHOR: wrt_repo:fetch]` `fetch`
Reads a URL (bytes or text).

### `[@ANCHOR: wrt_repo:hrefs]` `hrefs`
Relative links of a directory listing page.

### `[@ANCHOR: wrt_repo:vkey]` `vkey`
Sort key of a dotted version.

### `[@ANCHOR: wrt_repo:package_format]` `package_format`
apk from OpenWrt 25.12 on, ipk before.

### `[@ANCHOR: wrt_repo:tree_id]` `tree_id`
Hash of the package sources: `openwrt/` and the crates under `daemons/` that the packages compile. A change means a rebuild.

### `[@ANCHOR: wrt_repo:run]` `run`
Runs a command and raises on a non-zero exit.

### `[@ANCHOR: wrt_repo:copy_tools]` `copy_tools`
Keeps the SDK's apk and usign (wrapper scripts with their loader and libraries) for signing after the SDK is deleted.

### `[@ANCHOR: wrt_repo:publish_feed]` `publish_feed`
Indexes and signs one feed directory (apk or opkg).

### `[@ANCHOR: wrt_repo:free_gb]` `free_gb`
Free space of a path, for the AREDN start check.

### `[@ANCHOR: wrt_repo:write_json]` `write_json`
Atomic write of state.json and index.json.

### `[@ANCHOR: wrt_repo:main]` `main`
One run: discover, build what is new, publish, write the index; takes a lock so only one run builds.

Tests: `python3 -m unittest discover -s openwrt/repo/tests` (the publish tests use an unpacked SDK for apk and usign, found under
`$AGENT_WORK_ROOT/tools/openwrt-sdk`, default `~/agent_work`).
