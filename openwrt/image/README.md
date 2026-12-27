# hams-node x86-64 test image and smoke test

`build_test_image.sh -a APK_DIR -w WORKDIR` downloads the official OpenWrt 25.12.5 x86-64 Image Builder (sha256 checked), builds
a throwaway-key feed from the `.apk` files in APK_DIR with `../feed/build_feed.sh` (plus empty stand-ins for `jool-tools-siit` and
`kmod-jool-siit`, which the official feeds lack), and makes `WORKDIR/hams-test.img` with hams-node, hams-node-bird, hams-node-dns, hams-node-fw, bird2, luci-app-hams-node and LuCI.
The image trusts the throwaway key through `/etc/apk/keys`. No root; about 10 minutes the first time. Nothing is published.

`tools/smoke_test.py IMAGE` boots it in QEMU (KVM if available; the disk is a snapshot, nothing is written back), and over the
serial console checks: packages installed, `hams-node` starts and is enabled, uhttpd runs, `ubus call hams-node status`
answers, LuCI answers (login page, HTTP 403) and serves the hams-node view. Exit 0 = pass. Run as an agent_procs job:

    agent_procs.py run owrt-smoke --timeout 600 --mem-max 4G -- python3 -I openwrt/image/tools/smoke_test.py WORKDIR/hams-test.img

Build the .apk files first with the SDK (`../hams-node/README.md`; the luci app builds in an SDK that has only the `hams` feed).
Node-network checks (uci-driven, throwaway test values): `hams-node-bird` renders, `bird -p` parses and its own instance runs; `hams-node-dns` forwards
`x.ham` to a stub dnsmasq on 127.0.0.2:5353 and public names stay off it; `hams-node-fw` loads the ham zone, a connection from the host through QEMU's
forward is dropped until `tcp:80` is opened in uci; `hams-node-wg` refuses an interface set to rf. With `-n NEWER_APK_DIR` (the same packages built with a higher PKG_RELEASE) the image carries a local signed feed in /root/update-feed; the
smoke test serves it on 127.0.0.1 and checks that `hams-node-update` rolls back on a failing health check and installs the newer version on a pass.
Enrolment: `tools/enroll-stub` (CGI answering `poll` and `unenroll`, served by uhttpd on 127.0.0.1:8098) lets the test enrol with a token, make a WireGuard
interface with a peer, and check that `hams-node-enroll unenroll` revokes at the stub and removes the peer, interface, key, token and settings.
Not exercised: a live route-server session (no /40 yet),
Jool SIIT itself (stand-ins), real enrolment, WireGuard peers. Tests: `python3 -m unittest discover -s openwrt/image/tests`.

`tools/hams_ssh_test.py ROOTFS_IMG KERNEL APK` (the official OpenWrt 25.12.5 armsr-armv7 ext4-rootfs.img, unpacked, and kernel.bin; QEMU `virt` with a Cortex-A15, no root; APK is
`hams-dropbear` built with the mvebu/cortexa9 SDK by copying `../hams-ssh` to `package/hams-ssh`): installs the arm_cortex-a9 package, runs the `hams-node-ssh-none` service with a throwaway CA, fetches
roots and CRL from a server on the host, logs in with `hams-ssh` from the guest to itself and checks that a revoked certificate is refused. `hams-node-ssh-none`'s files are copied in, not installed
as a package. Passed 2026-12-27, about 6 minutes:

    agent_procs.py run owrt-ssh --timeout 1200 --mem-max 4G -- python3 -I -u openwrt/image/tools/hams_ssh_test.py ROOTFS_IMG KERNEL APK

`tools/inspect_test.py IMAGE BINARY` (stock image, QEMU with a second NIC for `apk add kmod-nfnetlink-queue kmod-nft-queue`, a throwaway HTTP server on the host
for the `x86_64-unknown-linux-musl` `hams_flow_inspect` from `daemons/hams_flow_inspect/tools/cross_build.sh`; HAM-0023): installs the `hams-flow-inspect` package files, starts it and the boundary,
and checks in the real kernel that queue 97 is bound by the inspector and that `hams-node-fw ensure -r rf0` puts the radio in the `rf_ifaces` set of both tables. Needs the `hams-node-fw` and boundary init
that add the radio to both sets. Verified on OpenWrt 25.12.5 x86-64 (kernel 6.12.94).

`tools/lan_test.py IMAGE` (stock or test image, QEMU, no root): copies `hams-node-lan` in over the console, applies `2001:db8:ab40:10::/60`
and checks that netifd gives br-lan `2001:db8:ab40:10::1/64`, odhcpd runs, and `remove` takes the /64 out of netifd's interface status
(the kernel address lingers a while). Verified on OpenWrt 25.12.5 x86-64. It does not check a client's address (one guest only).

mTLS management test: `build_test_image.sh -a APK_DIR -w WORKDIR -t FIXTURES/overlay` (an `hams-node-mtls-*.apk` in APK_DIR adds it, nginx-ssl and
openssl-util to the image), where `tools/mtls_test.py fixtures FIXTURES` makes a TEST CA, the owner/other/revoked/rogue client certificates
and the overlay; `tools/mtls_test.py run IMAGE FIXTURES` boots it and checks the HTTPS port with `openssl s_client` in the guest.

`tools/ssh_test.py IMAGE` (stock image, QEMU, no root; ssh from the host through a forwarded port): `hams-node-ssh` against the real dropbear: password login works before `apply`; after it only the owner's key logs in and the password is refused; `off` gives the password back and keeps the owner's own key. Verified on OpenWrt 25.12.5 x86-64. It also logs in with an ECDSA P-256 member-certificate key after `apply`, which needs the ECDSA dropbear: stock dropbear has none, so build the image with `build_ecc_dropbear.sh -s SDK -o DIR` (OpenWrt's dropbear with `CONFIG_DROPBEAR_ECDSA`, release +1000, so apk prefers it) and `build_test_image.sh ... -d DIR` (`HAMS_IMAGE_PACKAGES=dropbear` makes a small image for this test only). On a stock image that one check fails by design.

`tools/endpoint_test.py IMAGE` (stock image, QEMU with a second NIC for `apk add openssl-util`): copies `hams-node-endpoint` in, runs it with a
stand-in `uclient-fetch` that keeps the request body, and checks on the host that the body's MAC equals the portal's formula and that the
private key is not in it. Verified on OpenWrt 25.12.5 x86-64 (busybox ash, `openssl base64`, `hexdump`; the image has no `base64` or `od`).

`tools/internet_gone_test.py IMAGE` (QEMU, no root, needs the host's internet for about a minute): the "internet gone" scenarios of the
disaster-mode to-do. Two guests are joined by a QEMU socket link (eth1, the simulated RF link, nothing encrypted); unbound is
installed over the user-mode NIC, which is then cut. With the internet cut it checks that a cached `.ham` zone resolves (`hams-node-zone`, anycast unreachable), that a
deprecation-list entry still keeps a key out of WireGuard (`hams-node-wg`), and the clock scenarios of `hams-node-time` (no GPS, no internet and
no GPS, spoofed GPS alone, spoofed GPS against a good source). About 6 minutes:

    agent_procs.py run owrt-gone --timeout 1800 --mem-max 6G -- python3 -I -u openwrt/image/tools/internet_gone_test.py WORKDIR/hams-test.img

`tools/linkstate_route_test.py IMAGE` (QEMU, no root, no internet at all): the route comparison of HAM-0024 section 14. IMAGE is built with `-l` (the static
`hams_node_linkstate`) and `HAMS_IMAGE_PACKAGES="bird2 ip-full"`. Three hub guests in a line run real BIRD (eBGP between neighbours, a configuration the test writes; no product
configuration has BGP between hubs) beside `hams_node_linkstate` in shadow mode, with routing files signed by a throwaway CA that each hub's daemon publishes itself. The
computed routes must equal BIRD's on all three; then shadow is turned off and the kernel must pick the link-state route (metric 50) over BIRD's (100), which stays as fallback.
About 4 minutes:

    agent_procs.py run owrt-routes --timeout 900 --mem-max 4G -- python3 -I -u openwrt/image/tools/linkstate_route_test.py WORKDIR/hams-test.img

`tools/ondemand_test.py IMAGE` (stock image, QEMU, no root; the guest needs the host's internet once for `wireguard-tools`, `kmod-wireguard`, `ip-full`): the on-demand
tunnel daemon with real WireGuard peers. Inside the one guest, network namespaces `lan` (a client of the router's /60) and `far` (a member's router with WireGuard) are
joined by veth links; `hams-node-ondemand` and its init script run unchanged (real nft ruleset, `wg`), only the directory lookup is a stand-in `uclient-fetch`. Checks: an rf link
is refused; the first packets from the LAN client to a member /60 make the peer and are delivered through it; a suspended and an unknown /60 create nothing; idle expiry
(1 minute) removes the peer and new traffic makes it again; 256 more members fill the table, which stays at 256; the RSS of all daemon processes stays under 8 MB. About 10 minutes:

    agent_procs.py run owrt-ondemand --timeout 2400 --mem-max 4G -- python3 -I -u openwrt/image/tools/ondemand_test.py WORKDIR/stock-25.12.5.img

`tools/siit_netns_test.py IMAGE` (stock image, QEMU, no root; the guest needs the host's internet once for `kmod-jool-netfilter`, `jool-tools-netfilter`, `ip-full`, `tcpdump`, `socat`, `ethtool`):
the stateless SIIT round trip with real Jool. The real `hams-node-siit render` + `apply` load the instance from a registry export (`ham.ipv6.siit.domain._gateway_config()` format);
namespace `six` is an IPv6 host inside the mesh /96, namespace `four` the AREDN host 10.1.2.3. Checks: ICMP echo, TCP (60 kB) and UDP both ways with identical payloads; tcpdump -vv
on both hosts (offload off) shows every packet with a correct checksum; an address of another domain and 64:ff9b::/96 are not translated; a second `apply` succeeds, and an export without the mesh removes its loaded instance. About 3 minutes (passed 2026-12-27):

    agent_procs.py run owrt-siit --timeout 1500 --mem-max 4G -- python3 -I -u openwrt/image/tools/siit_netns_test.py WORKDIR/stock-25.12.5.img

`tools/siit_aredn_test.py AREDN_IMAGE HOST_IMAGE APKDIR` runs the same checks with the gateway on the STOCK AREDN 4.26.10.0 x86-64 image (the AREDN kernel has no network namespaces, so the two hosts are
OpenWrt VMs on QEMU socket links). The Jool apks of `openwrt/aredn-jool` (x86-64) are served to the gateway over loopback HTTP; the real `hams-node-siit` loads the instance. Passed 3 of 3 runs
on 2026-11-24 (one earlier run lost the link because the hosts connected before the gateway listened; fixed with a 3 s wait). About 6 minutes:

    agent_procs.py run owrt-siit-aredn --timeout 1800 --mem-max 6G -- python3 -I -u openwrt/image/tools/siit_aredn_test.py WORKDIR/aredn-4.26.10.0-x86-64.img WORKDIR/stock-25.12.5.img ~/workspace/tmp/aredn_jool_apks/x86-64

`tools/hub_offline_test.py IMAGE BIN_DIR` (HAM-0026, no internet at all: three guests, `-netdev user,restrict=on` plus QEMU socket links; a throwaway test CA made by the test): a hub guest (K6BP) admits a new router guest (KJ6NEW) with the real `hams_hub_issue admit` (the router makes its own key and request), publishes the grant list on its own local endpoint of `hams_node_linkstate` (`publish 127.0.0.1:7375`), the router joins link-state and receives the hub's `hamlink-hub-revoked` list, `hams-ssh-certs peer` (what Dropbear runs) accepts its chain at the hub; a router (W1RTR) with a certificate from another hub (N0CALL) gets nothing and its ssh chain is refused; revoking KJ6NEW's serial makes the ssh check refuse it and, at the hub's next certificate frame, cuts it off from later lists. Dropbear itself is not run. The image needs `openssl-util` and `coreutils-od` (`HAMS_IMAGE_PACKAGES="openssl-util coreutils-od"`, an empty-package apk dir needs one placeholder .apk), the binaries are `cargo build --release --locked --features vendored --target x86_64-unknown-linux-musl --bin hams_node_linkstate --bin hams_hub_issue` with `CC_x86_64_unknown_linux_musl=musl-gcc`. Passed 2026-12-09, about 6 minutes:

    agent_procs.py run owrt-hub --timeout 900 --mem-max 4G -- python3 -I -u openwrt/image/tools/hub_offline_test.py WORKDIR/hams-test.img BIN_DIR
