#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Boot a stock OpenWrt x86-64 image in QEMU (network needed for `apk add`), install hams-flow-inspect the way the package does (its init script,
table file and the static binary, fetched from a throwaway HTTP server on the host), add a radio with `hams-node-fw ensure -r`, and check in the
real kernel: kmod-nfnetlink-queue and kmod-nft-queue load the table, procd runs the inspector on queue 97, and the radio is in the rf_ifaces
set of both hams_inspect and hams_boundary. Usage: inspect_test.py IMAGE BINARY [--timeout S]. Run through agent_procs.py. Exit 0 = pass."""

import argparse
import http.server
import pathlib
import socketserver
import sys
import threading
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from smoke_test import BOOT_PROMPT, Console, free_port  # noqa: E402
from lan_test import push  # noqa: E402

NODE = pathlib.Path(__file__).resolve().parents[2] / "hams-node" / "files"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("image")
    ap.add_argument("binary", type=pathlib.Path, help="x86_64-unknown-linux-musl hams_flow_inspect from tools/cross_build.sh")
    ap.add_argument("--timeout", type=int, default=300)
    args = ap.parse_args()
    port = free_port()

    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=str(args.binary.parent), **k)

        def log_message(self, *a):
            pass

    srv = socketserver.TCPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    # a stock image has the LAN on the first NIC and the WAN on the second: the second one gives the guest internet for apk and the host server
    con = Console(args.image, extra=["-netdev", "user,id=n1", "-device", "virtio-net-pci,netdev=n1"])
    failures = []

    def check(name, ok, detail=""):
        print("%s %s %s" % ("PASS" if ok else "FAIL", name, detail))
        if not ok:
            failures.append(name)

    def run(cmd, t=60):
        res = con.run(cmd, t)
        return res[0] if res else ""

    try:
        if con.wait_for(lambda b: BOOT_PROMPT in b or None, args.timeout) is None:
            print("FAIL boot: no console prompt")
            return 1
        con.send("\n")
        time.sleep(8)
        out = run("sleep 10; for i in 1 2 3 4 5 6; do apk update >/dev/null 2>&1 && break; sleep 5; done; apk add kmod-nfnetlink-queue kmod-nft-queue nftables-json 2>&1 | tail -3; ls /lib/modules/*/ | grep -i queue", 300)
        check("the package's dependencies install", "ERROR" not in out and "unable" not in out and "nfnetlink_queue" in out and "nft_queue" in out, out.strip().replace("\r\n", " | ")[-300:])
        out = run("mkdir -p /etc/hams-flow-inspect; wget -O /usr/sbin/hams_flow_inspect http://10.0.2.2:%d/%s && chmod 755 /usr/sbin/hams_flow_inspect; wc -c /usr/sbin/hams_flow_inspect 2>&1" % (port, args.binary.name), 120)
        check("binary fetched", str(args.binary.stat().st_size) in out, out.strip())
        push(con, NODE / "etc/hams-flow-inspect/hams_inspect.nft", "/etc/hams-flow-inspect/hams_inspect.nft")
        push(con, NODE / "etc/init.d/hams-flow-inspect", "/etc/init.d/hams-flow-inspect")
        push(con, NODE / "etc/init.d/hams-node-boundary", "/etc/init.d/hams-node-boundary")
        run("mkdir -p /etc/hams-node")
        push(con, NODE / "etc/hams-node/boundary.nft", "/etc/hams-node/boundary.nft")
        push(con, NODE / "usr/sbin/hams-node-fw", "/usr/sbin/hams-node-fw")
        run("touch /etc/config/hams_node_fw; uci set hams_node_fw.main=fw; uci set hams_node_fw.main.enabled=0; uci commit hams_node_fw; ip link add rf0 type dummy; ip link set rf0 up")
        out = run("/etc/init.d/hams-flow-inspect start; echo start=$?; /etc/init.d/hams-node-boundary start; echo bstart=$?; sleep 2; ps | grep '[h]ams_flow_inspect'; cat /proc/net/netfilter/nfnetlink_queue", 60)
        check("table loads and the inspector runs on queue 97", "start=0" in out and "bstart=0" in out and "hams_flow_inspect --queue 97" in out and " 97 " in out, out.strip().replace("\r\n", " | ")[-300:])
        out = run("hams-node-fw ensure -r rf0; echo ensure=$?; nft list set inet hams_inspect rf_ifaces; nft list set inet hams_boundary rf_ifaces", 60)
        check("a radio joins both sets", "ensure=0" in out and out.count('"rf0"') == 2, out.strip().replace("\r\n", " | ")[-300:])
        out = run("/etc/init.d/hams-flow-inspect stop; nft list tables")
        check("stop removes the inspector's table", "hams_inspect" not in out and "hams_boundary" in out, out.strip().replace("\r\n", " | ")[-200:])
    finally:
        con.close()
        srv.shutdown()
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
