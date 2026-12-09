# hams_flow_inspect runbook (coordinator)

What it is: HAM-0023 (hams_com `ham_rfc/rfcs/HAM-0023-rf-packet-inspector.md`). An NFQUEUE program plus the nft table `inet hams_inspect`. Only packets that touch an interface in the table's `rf_ifaces` set are queued; the set is empty on both prototype hosts, so nothing matches and the host's traffic is untouched. The functional proof is `tests/test_netns.py` on the dev box, not a run on a prototype host.

## What was found (read-only, 2026-12-04)

| Host | Architecture | OS and kernel | nft | NFQUEUE | libnetfilter_queue |
| --- | --- | --- | --- | --- | --- |
| Turris Omnia, root@192.168.10.1 | armv7l, OpenWrt `arm_cortex-a9_vfpv3-d16`, musl | Turris OS 9.1.5, kernel 6.6.159 | 1.1.1 | kernel built with `NETFILTER_NETLINK_QUEUE=m` and `NFT_QUEUE=m`, but the module files are NOT on the box: `kmod-nfnetlink-queue` and `kmod-nft-queue` are not installed (`kmod-nfnetlink`, `kmod-nfnetlink-log`, `kmod-nft-core` are) | `libnetfilter-queue` 1.0.5 is installed; the program does not use it |
| hams1, ai@10.99.0.1 | x86_64, glibc | Debian 13, kernel 6.12.111 | 1.1.3 (`/usr/sbin/nft`, not on the ai user's PATH) | `nfnetlink_queue.ko.xz` and `nft_queue.ko.xz` present, not loaded; `modprobe` loads them | not installed; not needed |

Neither host has an RF interface (Turris: eth, lan, br-lan, wg_omnia, phy0/phy1-ap0 Wi-Fi access points; hams1: enp1s0, wg0, vh_hamsnet). Do not add one to the set on a prototype host.

## Build

From `hams_open/daemons/hams_flow_inspect` on the dev box (nice, one cargo at a time):

    CARGO_TARGET_DIR=/home/bruce/agent_work/target/hams_flow_inspect nice -n 15 env CARGO_BUILD_JOBS=6 tools/cross_build.sh

Static binaries, about 360 KB: `$CARGO_TARGET_DIR/dist/armv7-unknown-linux-musleabihf/hams_flow_inspect` (Turris), `.../x86_64-unknown-linux-musl/...` (hams1), `.../aarch64-unknown-linux-musl/...` (other arm64 hosts). Delete the target dir afterwards.

## Install on the Turris Omnia

1. `scp -i ~/.secrets/turris-omnia/ai_ed25519 -o IdentitiesOnly=yes -o BatchMode=yes` the armv7 binary, `install.sh` and `hams_inspect.nft` to `/tmp/hfi/` (keep `install.sh` and `hams_inspect.nft` in one directory).
2. `opkg update && opkg install kmod-nfnetlink-queue kmod-nft-queue` (the Turris has neither today; check the packages exist for kernel 6.6.159 first; if not, stop and report).
3. `sh /tmp/hfi/install.sh install /tmp/hfi/hams_flow_inspect`. The script checks that the kernel accepts the table (`nft -c`), copies the files, writes `/etc/init.d/hams-flow-inspect` (procd, respawn), enables and starts it.
4. Check (below). The binary lives in `/usr/sbin`, 360 KB of flash; the table file is under `/etc/hams-flow-inspect/`.

## Install on hams1 (prototype only)

Per the hams1 rules this is the coordinator's deploy, not an agent's: `sudo sh install.sh install hams_flow_inspect` with the x86_64 binary. The script runs `modprobe nfnetlink_queue nft_queue` itself and writes `/etc/systemd/system/hams-flow-inspect.service`. hams1 is not on RF; this only exercises the install path.

## Check

- `nft list table inet hams_inspect` shows the table with `elements` absent in `rf_ifaces`.
- `cat /proc/net/netfilter/nfnetlink_queue` shows queue 97 bound (a peer portid, 0 queued).
- `cat /run/hams-flow-inspect.counts` (Turris: `/var/run/...`) is rewritten about once a second (`flows 0`, plus `passed` and `dropped_<kind>_<cause>` lines once there is something to count). Nothing is dropped while `rf_ifaces` is empty.
- systemd: `systemctl status hams-flow-inspect`; procd: `/etc/init.d/hams-flow-inspect status`; logs `journalctl -u hams-flow-inspect` or `logread -e hams_flow_inspect`. Each drop is one line: kind, `src port > dst port`, cause.

## Update

Build, copy the new binary, run `install.sh install BINARY` again; it replaces the files and restarts the service. During the restart the queue has no listener and flows touching RF on 80, 2022, 8443 and 53 are dropped for a second or two (none on a prototype host).

## Failure behaviour

The queue rules have no bypass: the program stopped, crashed or too slow means packets that touch `rf_ifaces` on the inspected ports are dropped. Systemd and procd restart it after a crash. If the table cannot load, the service does not start (the old table is deleted first, so the host is back to no table, which on a host with no RF interface is no change). Packets that do not touch `rf_ifaces` are never queued, so a crash of the program has no effect on a prototype host.

## Remove

`sh install.sh uninstall` stops and disables the service, deletes the table and removes the files. The kernel modules stay.

## Not done here (to-dos)

Adding radios to `rf_ifaces` from `hams-node-fw ensure -r`, packaging into the hams-node image (procd file, kmod dependencies), and running on a real RF interface.

Relay side (Linux): built in hams_com #14284. The relay's privileged helper configuration has an `rf IFACE...` line; enabling router mode adds those interfaces to `inet hams_inspect rf_ifaces` and fails if this table is not installed. The macOS and Windows feed (pf and WFP have no NFQUEUE) is still undesigned.
