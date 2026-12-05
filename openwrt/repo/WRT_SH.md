# wrt.sh, the one-line installer

    wget -qO- https://hams.com/wrt.sh | sh          # install
    wget -qO- https://hams.com/wrt.sh | sh -s undo  # remove everything it added

`wget` is used because stock OpenWrt has no curl (its `wget` is uclient-fetch and does HTTPS). The script reads `/etc/openwrt_release`
(and `/etc/mesh-release` on AREDN), picks the feed (`openwrt/<series>/<arch>` or `aredn/<release>/<target>` under
`https://hams.com/packages/`, built by `build_repo.py`), refuses with a message when that feed does not exist (unsupported release,
snapshot, architecture), installs the hams.com package key (apk: `/etc/apk/keys/hams-feed.pem`; opkg: `/etc/opkg/keys/hams-<id>`),
writes the feed line (apk: `/etc/apk/repositories.d/hams.list`; opkg: a `src/gz hams` line in `customfeeds.conf`), installs
`hams-gateway` and prints what it changed. `undo` removes the package (with its now unneeded dependencies), the feed line and the key.

Tests: `python3 -m unittest openwrt/repo/tests/test_wrt_sh.py` (fake root, fake wget, stand-in apk/opkg; the opkg test checks the key file
name against the SDK's `usign -F`). Acceptance on a QEMU image and a read-only dry run on the Turris happen after the repository is published.
