#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Run the arm_cortex-a9 hams-dropbear package on an emulated OpenWrt armsr/armv7 node (QEMU, no root; the guest needs the host's internet once for the
package's dependencies). The node side of hams-node-ssh-none is copied in, fetches the roots and CRL with the real hams-ssh-fetch from a throwaway server on the
host, and the hams-ssh client in the guest logs in with a certificate of a throwaway CA; a revoked certificate is then refused.

Usage: hams_ssh_test.py ROOTFS_IMG KERNEL APK [--timeout S]. ROOTFS_IMG and KERNEL are the official armsr-armv7 ext4-rootfs.img (unpacked) and kernel.bin;
APK is hams-dropbear built with the mvebu/cortexa9 SDK of the same release. Run through agent_procs.py. Exit 0 = pass."""

import argparse
import functools
import hashlib
import http.server
import pathlib
import queue
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time

OPENWRT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(OPENWRT / "image" / "tools"))
sys.path.insert(0, str(OPENWRT / "hams-ssh" / "tests"))
from smoke_test import BOOT_PROMPT, Console, free_port  # noqa: E402
import test_throwaway_ca as throwaway_ca  # noqa: E402

NODE = OPENWRT / "hams-node" / "files"
ADDRESS = "192.168.1.1"  # br-lan of a stock image, standing in for the radio interface
APK_ARCH = "arm_cortex-a9_vfpv3-d16"


class ArmConsole(Console):
    def __init__(self, image, kernel):
        cmd = ["qemu-system-arm", "-M", "virt", "-cpu", "cortex-a15", "-m", "512", "-smp", "2", "-display", "none", "-monitor", "none", "-serial", "stdio",
               "-kernel", kernel, "-append", "root=/dev/vda rootwait console=ttyAMA0", "-drive", "file=%s,format=raw,if=virtio,snapshot=on" % image,
               "-netdev", "user,id=n0,net=192.168.1.0/24,restrict=on", "-device", "virtio-net-pci,netdev=n0",
               "-netdev", "user,id=n1", "-device", "virtio-net-pci,netdev=n1"]
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.buf = ""
        self.q = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()


def publish_crl(www, crl, version):
    """The layout of the hams.com broadcast channel crl-identity that hams-ssh-fetch reads."""
    channel = b"crl-identity"
    ident = hashlib.sha256(b"hams-bcast-v1\0hams.com\0" + channel).digest()[:16]
    where = www / "bcast" / ident.hex()
    where.mkdir(parents=True, exist_ok=True)
    (where / "head").write_bytes(ident + struct.pack(">H", 8) + b"hams.com" + struct.pack(">H", len(channel)) + channel + struct.pack(">Q", version))
    throwaway_ca.openssl("crl", "-in", str(crl), "-outform", "DER", "-out", str(where / str(version)))


def make_fixtures(www, apk):
    """Everything the guest downloads: the package, the node files and throwaway certificates. Returns the CA and the member certificate."""
    ca = throwaway_ca.ThrowawayCA(www.parent / "ca")
    node_cert, node_key = ca.issue("node", callsign="W1AW", eku="serverAuth", san="IP:" + ADDRESS)
    member_cert, member_key = ca.issue("member", callsign="K6BP")
    chain = ca.intermediates.read_text()
    (www / "node.pem").write_text(node_cert.read_text() + chain)
    shutil.copy(node_key, www / "node.key")
    (www / "cert.pem").write_text(member_cert.read_text() + chain)
    shutil.copy(member_key, www / "member.key")
    (www / "member-ca.pem").write_text(ca.anchors.read_text() + chain)
    shutil.copy(apk, www / "hams-dropbear.apk")
    shutil.copy(NODE / "etc/init.d/hams-node-ssh-none", www / "init")
    shutil.copy(NODE / "etc/config/hams_node_ssh_none", www / "config")
    shutil.copy(NODE / "etc/hams_node_ssh_none.banner", www / "banner")
    publish_crl(www, ca.crl(), 1)
    return ca, member_cert


def scenario(con, check, url, ca, member_cert, www):
    def run(cmd, timeout=120):
        res = con.run(cmd, timeout)
        return (res[0].replace("\r\n", "\n").strip(), res[1]) if res else ("TIMEOUT", -1)

    def step(name, cmd, ok, timeout=120):
        out, status = run(cmd, timeout)
        check(name, ok(out, status), out.replace("\n", " | ")[-500:])

    step("runtime dependencies install", "for i in 1 2 3 4 5 6; do apk update >/dev/null 2>&1 && break; sleep 5; done; apk add openssl-util coreutils-od shadow-useradd 2>&1 | tail -n 3",
         lambda o, s: "ERROR" not in o, 300)
    step("the arm_cortex-a9 package installs", "echo %s >> /etc/apk/arch; cd /tmp && wget -q %s/hams-dropbear.apk && apk add --allow-untrusted ./hams-dropbear.apk 2>&1; cd /" % (APK_ARCH, url),
         lambda o, s: "ERROR" not in o and "Installing hams-dropbear" in o, 180)
    step("every installed binary runs", "for b in /usr/sbin/hams-dropbear /usr/bin/hams-dbclient; do $b -V 2>&1; done; hams-dropbearkey -t ecdsa -f /tmp/k >/dev/null && echo keygen-ok",
         lambda o, s: o.count("Dropbear") >= 2 and "keygen-ok" in o)
    step("node files and throwaway certificates",
         "mkdir -p /etc/hams-ssh /etc/hams-node; for f in node.pem:/etc/hams-ssh/node.pem node.key:/etc/hams-ssh/node.key member-ca.pem:/etc/hams-node/member-ca.pem "
         "init:/etc/init.d/hams-node-ssh-none config:/etc/config/hams_node_ssh_none banner:/etc/hams_node_ssh_none.banner; do wget -q -O ${f#*:} %s/${f%%%%:*} || echo fail $f; done; "
         "chmod 755 /etc/init.d/hams-node-ssh-none; chmod 600 /etc/hams-ssh/node.key" % url, lambda o, s: s == 0 and "fail" not in o)
    step("uci setup", "touch /etc/config/hams_node_fw; uci set hams_node_fw.main=fw; uci add_list hams_node_fw.main.rf_iface=br-lan; uci commit hams_node_fw; "
         "uci set hams_node_ssh_none.main.url=%s; uci commit hams_node_ssh_none" % url, lambda o, s: s == 0)
    step("the service starts under procd", "/etc/init.d/hams-node-ssh-none start 2>&1; sleep 5; pgrep -af hams-dropbear; netstat -ltn | grep 2022; logread | grep -i 'hams' | tail -n 5",
         lambda o, s: "%s:2022" % ADDRESS in o and "0.0.0.0:2022" not in o)
    step("hams-ssh-fetch wrote anchors, intermediates and CRL", "cd /etc/hams-ssh; openssl x509 -noout -in anchors.pem && openssl x509 -noout -in intermediates.pem && openssl crl -noout -in crl.pem && cat crl.pem.identity.seq; cd /",
         lambda o, s: s == 0 and o.endswith("1"))
    step("port opened and cron line added", "uci get hams_node_fw.main.open; grep hams-node-ssh-none /etc/crontabs/root", lambda o, s: "tcp:2022" in o and "refresh" in o)
    step("client files and refresh", "export HOME=/root; d=$HOME/.config/hams-ssh; mkdir -p $d; for f in cert.pem member.key member-ca.pem; do wget -q -O $d/$f %s/$f; done; "
         "hams-dropbearconvert openssh dropbear $d/member.key $d/key 2>&1; HAMS_SSH_URL=%s hams-ssh refresh 2>&1; ls $d" % (url, url), lambda o, s: "anchors.pem" in o and "crl.pem" in o)
    login = "hams-ssh k6bp@%s 'echo SESSION-$(id -un)' </dev/null 2>&1; echo rc=$?" % ADDRESS
    step("a never-seen member logs in and gets an account", login + "; grep '^k6bp:' /etc/passwd; grep -c '^k6bp:[!*]' /etc/shadow; logread | grep hams-dropbear | tail -n 6; "
         "h=$(awk -F: '$1==\"k6bp\"{print $6}' /etc/passwd); [ -d \"$h\" ] && [ \"${h##*/}\" = k6bp ] && echo HOME-OK",
         lambda o, s: "SESSION-k6bp" in o and "rc=0" in o and "HOME-OK" in o)
    step("a second login works", login, lambda o, s: "SESSION-k6bp" in o and "rc=0" in o)
    ca.revoke(member_cert)
    publish_crl(www, ca.crl("crl2.pem"), 2)
    step("a revoked certificate is refused after the node refreshes", "/etc/init.d/hams-node-ssh-none refresh 2>&1; " + login, lambda o, s: "SESSION-k6bp" not in o and "rc=0" not in o)
    step("stop and cleanup", "/etc/init.d/hams-node-ssh-none stop; /etc/init.d/hams-node-ssh-none cleanup; sleep 2; netstat -ltn | grep -c 2022; uci -q get hams_node_fw.main.open; grep -c hams-node-ssh /etc/crontabs/root",
         lambda o, s: "tcp:2022" not in o and o.split() == ["0", "0"])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("image")
    ap.add_argument("kernel")
    ap.add_argument("apk")
    ap.add_argument("--timeout", type=int, default=300, help="seconds to wait for the boot")
    args = ap.parse_args()
    failures = []

    def check(name, ok, detail=""):
        print("%s %s %s" % ("PASS" if ok else "FAIL", name, detail), flush=True)
        if not ok:
            failures.append(name)

    with tempfile.TemporaryDirectory() as tmp:
        www = pathlib.Path(tmp) / "www"
        www.mkdir()
        ca, member_cert = make_fixtures(www, args.apk)

        class Handler(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *a):
                pass

        port = free_port()
        server = http.server.ThreadingHTTPServer(("127.0.0.1", port), functools.partial(Handler, directory=str(www)))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        con = ArmConsole(args.image, args.kernel)
        try:
            if con.wait_for(lambda b: BOOT_PROMPT in b or None, args.timeout) is None:
                print("FAIL boot: no console prompt")
                return 1
            con.send("\n")
            time.sleep(15)
            scenario(con, check, "http://10.0.2.2:%d" % port, ca, member_cert, www)
        finally:
            con.close()
            server.shutdown()
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
