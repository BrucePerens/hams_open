#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""HAM-0026 end to end, with no internet: a hub admits a new router offline, the router joins link-state, the ssh peer check accepts it; a router of another
hub is refused; revoking on `hamlink-hub-revoked` cuts the router off. Usage: hub_offline_test.py IMAGE BIN_DIR [--keep DIR]

Three OpenWrt x86-64 guests (QEMU, no root, `-netdev user,restrict=on` on eth0 so nothing reaches the host or the internet; the links are QEMU socket netdevs,
nothing encrypted): HUB (K6BP) with one link to each router, R1 (KJ6NEW, the router the hub admits) and R2 (W1RTR, holding a certificate from another hub, N0CALL).
The CA, the hub certificates and the member certificate that signs the hub's channels are a THROWAWAY test CA made here (openssl command line); no real key is
used or read. BIN_DIR holds the static musl `hams_node_linkstate` and `hams_hub_issue` (cargo build --release --features vendored --target
x86_64-unknown-linux-musl). IMAGE needs `openssl-util` (build_test_image.sh with HAMS_IMAGE_PACKAGES=openssl-util).

What is real: hams_hub_issue admit/revoke in the hub guest (the router's request is made in the router guest), hams_node_linkstate in all three guests
(admission by hub-issued certificate, the hub's publish endpoint, flooding over UDP, the revocation file it writes), and hams-ssh-certs (the check Dropbear runs
with the peer's chain) under busybox ash with the guest's openssl. What is not: Dropbear itself is not run (the stock OpenWrt Dropbear has no ECDSA and the
hams-dropbear build is for the host libc; hams-ssh/tests/test_hams_ssh_e2e.py runs it against the same script). Exit 0 = all checks passed."""

import argparse
import base64
import os
import pathlib
import queue
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = pathlib.Path(__file__).resolve().parent
OPENWRT = HERE.parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(OPENWRT / "hams-ssh" / "tests"))
import test_throwaway_ca as throwaway_ca  # noqa: E402
from smoke_test import BOOT_PROMPT, parse, wrap  # noqa: E402
from test_hams_ssh_certs import key_hex  # noqa: E402

HUB, OTHER_HUB = "K6BP", "N0CALL"
ROUTER, STRANGER = "KJ6NEW", "W1RTR"
BLOCK = "2001:db8:ab00:4000::/56"
OTHER_BLOCK = "2001:db8:ab00:5000::/56"
CERTS = OPENWRT / "hams-ssh" / "hams-ssh-certs"
PORT = 20000 + os.getpid() % 20000  # the two socket links use PORT and PORT + 1 on loopback of the host (QEMU's own link, not a guest service)
HELLO = 60  # the daemon's hello interval: a certificate is judged again once per hello

LINKSTATE_CONF = """me {me}
bind 0.0.0.0:7374
hubs /mnt/hubs
roots /mnt/root.pem
certs /mnt/operating.pem
crls /tmp/no-crl-held
issuer_keys /mnt/issuer_keys
attached {attached}
hub_revoked_out /tmp/hub-revoked
"""
HUB_ONLY = "publish 127.0.0.1:7375\n"


def mkfs_ext4():
    found = shutil.which("mkfs.ext4", path=os.environ.get("PATH", "") + ":/sbin:/usr/sbin")
    if not found:
        raise RuntimeError("mkfs.ext4 is needed to make the guests' data disks")
    return found


class Guest:
    """One QEMU guest on a serial console socket."""

    def __init__(self, name, image, data, work, links, mac):
        self.name = name
        sock = work / (name + ".sock")
        accel = ["-enable-kvm", "-cpu", "host"] if os.access("/dev/kvm", os.W_OK) else ["-cpu", "max"]
        cmd = ["qemu-system-x86_64", *accel, "-m", "256", "-smp", "1", "-display", "none", "-monitor", "none",
               "-serial", "unix:%s,server,nowait" % sock, "-drive", "file=%s,format=raw,if=virtio,snapshot=on" % image,
               "-drive", "file=%s,format=raw,if=virtio,readonly=on" % data,
               "-netdev", "user,id=n0,restrict=on", "-device", "virtio-net-pci,netdev=n0,mac=52:54:00:%02x:00:00" % mac]
        for i, link in enumerate(links, 1):
            cmd += ["-netdev", link.replace("ID", "l%d" % i), "-device", "virtio-net-pci,netdev=l%d,mac=52:54:00:%02x:00:%02x" % (i, mac, i)]
        self.proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(100):
            if sock.exists():
                break
            time.sleep(0.1)
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(str(sock))
        self.q = queue.Queue()
        self.buf = ""
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        while True:
            try:
                chunk = self.s.recv(4096)
            except OSError:
                return
            if not chunk:
                return
            self.q.put(chunk.decode("utf-8", "replace"))

    def wait_for(self, pred, timeout):
        end = time.time() + timeout
        while time.time() < end:
            res = pred(self.buf)
            if res is not None and res is not False:
                return res
            try:
                self.buf += self.q.get(timeout=1)
            except queue.Empty:
                continue
        return None

    def boot(self, timeout=300):
        if self.wait_for(lambda b: BOOT_PROMPT in b or None, timeout) is None:
            raise RuntimeError("%s: no console prompt" % self.name)
        self.s.sendall(b"\n")
        time.sleep(2)

    def run(self, cmd, timeout=60):
        """(output, exit status) of one shell line, or raises when it never completed."""
        tag = "t%d" % int(time.time() * 1000)
        self.buf = ""
        self.s.sendall((wrap(cmd, tag) + "\n").encode())
        res = self.wait_for(lambda b: parse(b, tag), timeout)
        if res is None:
            raise RuntimeError("%s: no answer to %r: %s" % (self.name, cmd, self.buf[-300:]))
        return res[0].replace("\r", ""), res[1]

    def put(self, path, text):
        """Write text to a guest file over the console (base64 in short lines: the serial console takes about 1000 characters per line)."""
        self.run("rm -f %s.b64" % path)
        data = base64.b64encode(text.encode()).decode()
        for i in range(0, len(data), 100):
            self.run("echo %s >> %s.b64" % (data[i:i + 100], path))
        out, rc = self.run("openssl base64 -d -A -in %s.b64 -out %s; echo done=$?" % (path, path))
        assert "done=0" in out, out

    def close(self):
        try:
            self.s.sendall(b"poweroff -f\n")
            self.proc.wait(timeout=20)
        except (subprocess.TimeoutExpired, OSError):
            self.proc.terminate()
            self.proc.wait(timeout=20)


def ssl(*args, **kw):
    return subprocess.run(["openssl", *args], check=True, capture_output=True, text=True, **kw).stdout


def pkcs8(key, out):
    ssl("pkcs8", "-topk8", "-nocrypt", "-in", str(key), "-out", str(out))


def fixtures(d):
    """The throwaway CA, the hub certificates (policy .2.5, hub-callsign extension), the hub operator's member certificate and key (PKCS8), the hub list and the
    guests' data directories. Returns the CA."""
    d = pathlib.Path(d)
    ca = throwaway_ca.ThrowawayCA(d / "ca", "Hub Offline Test")
    hub_cert, hub_key = ca.issue("hub", callsign=HUB, policy=throwaway_ca.POLICY_HUB, hub=HUB, days=4)
    other_cert, other_key = ca.issue("hub2", callsign=OTHER_HUB, policy=throwaway_ca.POLICY_HUB, hub=OTHER_HUB, days=4)
    member_cert, member_key = ca.issue("member", callsign=HUB, days=4)
    pkcs8(member_key, d / "member8.key")
    point = subprocess.run(["sh", "-c", "openssl x509 -in %s -noout -pubkey | openssl ec -pubin -conv_form uncompressed -outform DER 2>/dev/null | tail -c 65 | od -An -v -tx1 | tr -d ' \\n'" % member_cert],
                           check=True, capture_output=True, text=True).stdout  # a stand-in relay issuer key pin: the test hub list is shipped, not signed
    assert len(point) == 130
    ca.paths = {"hub": (hub_cert, hub_key), "hub2": (other_cert, other_key), "member": (member_cert, d / "member8.key"), "point": point}
    return ca


def data_dir(d, name, ca, binaries, extra):
    """The files of one guest, as a directory for mkfs.ext4 -d."""
    out = pathlib.Path(d) / ("data-" + name)
    out.mkdir()
    for b in binaries:
        shutil.copy(b, out / b.name)
    shutil.copy(CERTS, out / "hams-ssh-certs")
    shutil.copy(ca.anchors, out / "root.pem")
    shutil.copy(ca.intermediates, out / "operating.pem")
    (out / "hubs").write_text("hamlink-hubs 1\nhub %s %s\nhub %s %s\n" % (HUB, BLOCK, OTHER_HUB, OTHER_BLOCK))
    (out / "issuer_keys").write_text(ca.paths["point"] + "\n")
    for fname, content in extra.items():
        (out / fname).write_text(content)
    return out


def data_disk(d, directory):
    img = pathlib.Path(str(directory) + ".img")
    img.write_bytes(b"")
    os.truncate(img, 48 * 1024 * 1024)
    subprocess.run([mkfs_ext4(), "-q", "-d", str(directory), str(img)], check=True)
    return img


def serial_of(cert):
    return ssl("x509", "-in", str(cert), "-noout", "-serial").strip().split("=")[1].lower()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("image")
    ap.add_argument("bin_dir")
    ap.add_argument("--keep", help="keep the logs of the guests' daemons in this directory")
    args = ap.parse_args()
    bins = [pathlib.Path(args.bin_dir) / n for n in ("hams_node_linkstate", "hams_hub_issue")]
    failures = []

    def check(name, ok, detail=""):
        print("%s %s %s" % ("PASS" if ok else "FAIL", name, detail.strip().replace("\n", " | ")[-300:]), flush=True)
        if not ok:
            failures.append(name)

    tmp = tempfile.TemporaryDirectory()
    guests = []
    try:
        d = pathlib.Path(tmp.name)
        ca = fixtures(d)
        hub_cert, hub_key = ca.paths["hub"]
        member_cert, member_key = ca.paths["member"]
        chain = member_cert.read_text() + ca.intermediates.read_text()
        hub_conf = LINKSTATE_CONF.format(me=HUB, attached=HUB) + HUB_ONLY + "neighbour %s 192.168.50.2:7374 eth1\nneighbour %s 192.168.51.2:7374 eth2\n" % (ROUTER, STRANGER)
        hub_data = data_dir(d, "hub", ca, bins, {"hub.conf": hub_conf, "hub.pem": hub_cert.read_text(), "hub.key": hub_key.read_text(),
                                                 "member.key": member_key.read_text(), "chain.pem": chain})
        r1_conf = LINKSTATE_CONF.format(me=ROUTER, attached=HUB) + "present /tmp/chain.pem\nneighbour %s 192.168.50.1:7374 eth1\n" % HUB
        r2_conf = LINKSTATE_CONF.format(me=STRANGER, attached=OTHER_HUB) + "present /tmp/chain.pem\nneighbour %s 192.168.51.1:7374 eth1\n" % HUB
        r1_data = data_dir(d, "r1", ca, bins[:1], {"ls.conf": r1_conf})
        r2_data = data_dir(d, "r2", ca, bins[:1], {"ls.conf": r2_conf})
        image = pathlib.Path(args.image)
        hub = Guest("hub", image, data_disk(d, hub_data), d, ["socket,id=ID,listen=127.0.0.1:%d" % PORT, "socket,id=ID,listen=127.0.0.1:%d" % (PORT + 1)], 0x10)
        guests.append(hub)
        r1 = Guest("r1", image, data_disk(d, r1_data), d, ["socket,id=ID,connect=127.0.0.1:%d" % PORT], 0x11)
        r2 = Guest("r2", image, data_disk(d, r2_data), d, ["socket,id=ID,connect=127.0.0.1:%d" % (PORT + 1)], 0x12)
        guests += [r1, r2]
        for g in guests:
            g.boot()
        # the links: 192.168.50.0/24 hub-R1 and 192.168.51.0/24 hub-R2; the firewall and the wan dhcp client of the stock image are out of the way
        addrs = {hub: ["eth1 192.168.50.1/24", "eth2 192.168.51.1/24"], r1: ["eth1 192.168.50.2/24"], r2: ["eth1 192.168.51.2/24"]}
        for g, lines in addrs.items():
            g.run("mount -o ro /dev/vdb /mnt && cp /mnt/hams_node_linkstate /tmp/ && chmod +x /tmp/hams_node_linkstate; echo m=$?")
            g.run("/etc/init.d/firewall stop; ifdown wan; ifdown wan6; sleep 4", 60)
            for line in lines:
                dev, ip = line.split()
                g.run("ip link set %s up && ip addr add %s dev %s; echo a=$?" % (dev, ip, dev))
        out, _ = hub.run("ping -c 1 -W 2 192.168.50.2 2>&1 | tail -1; ping -c 1 -W 2 192.168.51.2 2>&1 | tail -1; ping -c 1 -W 2 1.1.1.1 2>&1 | tail -1", 40)
        check("the guests see each other on the links and have no way out", out.count("round-trip") == 2 and "unreachable" in out, out)
        out, _ = hub.run("cp /mnt/hams_hub_issue /tmp/ && chmod +x /tmp/hams_hub_issue && (/tmp/hams_node_linkstate /mnt/hub.conf > /tmp/ls.log 2>&1 &); sleep 2; cat /tmp/ls.log; pgrep hams_node_linkstate", 20)
        check("the hub's link-state daemon starts (publish endpoint on loopback)", out.strip().split()[-1].isdigit() and "hams_node_linkstate:" not in out, out)
        # the new router makes its own key and request, in its own guest
        out, rc = r1.run("openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout /tmp/r.key -out /tmp/r.csr -subj /CN=router 2>&1; echo rc=$?; cat /tmp/r.csr")
        csr1 = out[out.index("-----BEGIN"):out.index("-----END CERTIFICATE REQUEST-----") + len("-----END CERTIFICATE REQUEST-----")] + "\n"
        out, rc = r2.run("openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout /tmp/r.key -out /tmp/r.csr -subj /CN=router 2>&1; echo rc=$?; cat /tmp/r.csr")
        csr2 = out[out.index("-----BEGIN"):out.index("-----END CERTIFICATE REQUEST-----") + len("-----END CERTIFICATE REQUEST-----")] + "\n"
        # the hub operator vouches for KJ6NEW: certificate, /60 grant, published as seq 1 of the hub's grant channel, no hams.com call
        hub.put("/tmp/r1.csr", csr1)
        out, rc = hub.run("/tmp/hams_hub_issue admit --hub-key /mnt/hub.key --hub-cert /mnt/hub.pem --csr /tmp/r1.csr --call %s --block %s --grants /tmp/grants --out /tmp/r1.pem "
                          "--hub %s --key /mnt/member.key --chain /mnt/chain.pem --server 127.0.0.1:7375 2>&1" % (ROUTER, BLOCK, HUB), 60)
        check("hams_hub_issue admit signs KJ6NEW's certificate, grants a /60 and publishes seq 1", rc == 0 and "published seq 1" in out, out)
        r1_pem, _ = hub.run("cat /tmp/r1.pem")
        r1_pem = r1_pem[r1_pem.index("-----BEGIN"):r1_pem.rindex("-----END CERTIFICATE-----") + len("-----END CERTIFICATE-----")] + "\n"
        r1_cert = d / "r1.pem"
        r1_cert.write_text(r1_pem)
        # a router of another hub: N0CALL, which is not this hub, signs W1RTR's certificate (the same tool, on the host)
        other_cert, other_key = ca.paths["hub2"]
        (d / "r2.csr").write_text(csr2)
        done = subprocess.run([str(bins[1]), "admit", "--hub-key", str(other_key), "--hub-cert", str(other_cert), "--csr", str(d / "r2.csr"), "--call", STRANGER, "--block", OTHER_BLOCK,
                               "--grants", str(d / "grants2"), "--out", str(d / "r2.pem")], capture_output=True, text=True)
        check("hams_hub_issue admit for another hub signs W1RTR's certificate", done.returncode == 0, done.stderr)
        # the routers present [their certificate, their hub's certificate]
        r1.put("/tmp/chain.pem", r1_pem + hub_cert.read_text())
        r2.put("/tmp/chain.pem", (d / "r2.pem").read_text() + other_cert.read_text())
        # no CRL held anywhere: nothing is revoked, so the hub-issued certificate is accepted (HAM-0007 rule 15)
        for g in (r1, r2):
            g.run("(/tmp/hams_node_linkstate /mnt/ls.conf > /tmp/ls.log 2>&1 &); sleep 2; cat /tmp/ls.log", 20)
        # the hub publishes a revocation list for an unrelated serial (the channel's first message); only an admitted neighbour is sent it
        out, rc = hub.run("/tmp/hams_hub_issue revoke --revoked /tmp/revoked --serial 0f0f0f --hub %s --key /mnt/member.key --chain /mnt/chain.pem --server 127.0.0.1:7375 2>&1" % HUB, 30)
        check("hams_hub_issue revoke publishes the hub's first hamlink-hub-revoked list", rc == 0 and "published seq 1" in out, out)
        end = time.time() + 150
        got = ""
        while time.time() < end and "revoked 0f0f0f" not in got:
            time.sleep(5)
            got, _ = r1.run("cat /tmp/hub-revoked 2>&1")
        check("R1 is admitted by the hub and receives the hub's signed list over link-state", "revoked 0f0f0f" in got, got)
        out, _ = hub.run("cat /tmp/hub-revoked 2>&1")
        check("the hub holds its own list for hams-ssh-certs", "revoked 0f0f0f" in out, out)
        out, _ = r2.run("cat /tmp/hub-revoked 2>&1; cat /tmp/ls.log")
        check("R2 (certificate of another hub) receives nothing from the hub", "No such file" in out.split("\n")[0], out)
        # a router presenting ANOTHER router's chain (a chain is public): W1RTR restarts presenting KJ6NEW's, which is not its own callsign's, and is refused (HAM-0026, #4198)
        r2.put("/tmp/chain.pem", r1_pem + hub_cert.read_text())
        r2.run("kill $(pgrep hams_node_linkstate); sleep 1; sed 's/^attached .*/attached %s/' /mnt/ls.conf > /tmp/ls2.conf; (/tmp/hams_node_linkstate /tmp/ls2.conf > /tmp/ls.log 2>&1 &); sleep 2; echo restarted" % HUB, 20)
        time.sleep(2 * HELLO + 20)
        out, _ = r2.run("cat /tmp/hub-revoked 2>&1")
        check("R2 presenting KJ6NEW's chain (not its own callsign's) is refused and receives nothing", "No such file" in out.split("\n")[0], out)
        # the ssh peer check the none Dropbear runs, in the hub guest, with each router's presented chain
        algo, hexkey = key_hex(r1_cert)
        stranger_algo, stranger_hex = key_hex(d / "r2.pem")

        def peer(presented, user, a, h):
            hub.put("/tmp/presented.pem", presented)
            return hub.run("sh /mnt/hams-ssh-certs -a /mnt/root.pem -i /mnt/operating.pem -H %s -R /tmp/hub-revoked -p /tmp/passwd peer server %s %s %s < /tmp/presented.pem 2>&1" % (HUB, user, a, h), 60)

        hub.run("touch /tmp/passwd")
        out, rc = peer(r1_pem + hub_cert.read_text(), ROUTER.lower(), algo, hexkey)
        check("ssh peer: KJ6NEW's hub-issued certificate is accepted at its hub", rc == 0, out)
        out, rc = peer((d / "r2.pem").read_text() + other_cert.read_text(), STRANGER.lower(), stranger_algo, stranger_hex)
        check("ssh peer: W1RTR's certificate from another hub is refused", rc != 0 and "attached" in out, out)
        # revocation: the hub revokes KJ6NEW's certificate on hamlink-hub-revoked
        serial = serial_of(r1_cert)
        out, rc = hub.run("/tmp/hams_hub_issue revoke --revoked /tmp/revoked --serial %s --hub %s --key /mnt/member.key --chain /mnt/chain.pem --server 127.0.0.1:7375 2>&1" % (serial, HUB), 30)
        check("hams_hub_issue revoke lists KJ6NEW's certificate serial and publishes seq 2", rc == 0 and "published seq 2" in out, out)
        time.sleep(3)
        out, rc = peer(r1_pem + hub_cert.read_text(), ROUTER.lower(), algo, hexkey)
        check("ssh peer: the revoked certificate is refused", rc != 0 and "revoked by hub" in out, out)
        # link-state: at its next certificate frame (one per hello) the hub judges KJ6NEW again and cuts it off; a later list does not reach it
        time.sleep(HELLO + 20)
        out, rc = hub.run("/tmp/hams_hub_issue revoke --revoked /tmp/revoked --serial 0e0e0e --hub %s --key /mnt/member.key --chain /mnt/chain.pem --server 127.0.0.1:7375 2>&1" % HUB, 30)
        check("the hub publishes seq 3", rc == 0 and "published seq 3" in out, out)
        time.sleep(15)
        got, _ = r1.run("cat /tmp/hub-revoked 2>&1")
        check("the revoked router is cut off: it still holds seq 2 (its own revocation) and never got seq 3", ("revoked " + serial) in got and "revoked 0e0e0e" not in got, got)
        got, _ = r2.run("cat /tmp/hub-revoked 2>&1")
        check("R2 still holds nothing", "No such file" in got, got)
        if args.keep:
            keep = pathlib.Path(args.keep)
            keep.mkdir(parents=True, exist_ok=True)
            for g in guests:
                out, _ = g.run("cat /tmp/ls.log 2>&1")
                (keep / (g.name + ".log")).write_text(out)
    finally:
        for g in guests:
            g.close()
        tmp.cleanup()
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
