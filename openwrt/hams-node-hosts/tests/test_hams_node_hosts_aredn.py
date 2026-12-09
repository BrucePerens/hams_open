# SPDX-License-Identifier: GPL-2.0-or-later
"""hams-node-hosts on a virtual AREDN node: design note section 10 item 7 and the AREDN half of item 8. Boots AREDN's own x86-64 image
(`aredn-4.26.10.0-x86-64-generic-ext4-combined.img.gz`, downloads.arednmesh.org/releases/4/26/4.26.10.0/targets/x86/64/, sha256 pinned
below) in QEMU with user-mode networking only (no bridge, no radio), installs the init script and the renderer (static musl build) from a
read-only data disk, starts the service and queries AREDN's own dnsmasq through a forwarded UDP port: hosts-file AAAA under `filter-AAAA`,
`addn-hosts` and `no-round-robin` from /tmp/dnsmasq.d, PTR for every address, the reload with DHCP leases present, and the reload time with
the table at the node limit (D10: 8,000 names). Set HAMS_AREDN_IMAGE to the downloaded .img.gz; without it, or without qemu, /dev/kvm, the
musl target, mkfs.ext4 or dig, the test skips."""

import gzip
import hashlib
import json
import os
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from test_hams_node_hosts import CRATE, INITD, SEARCH  # noqa: E402

IMAGE_SHA256 = "8f642e20cc8d8a1349d80ada6c37555f4c15db4122fa626474615c0a5b4feb8f"
MUSL = "x86_64-unknown-linux-musl"
UCI = HERE.parent / "files" / "etc" / "config" / "hams_node_hosts"
LOOPBACK = "127.0.0.1"  # burn-ignore-self-hosted-server
NAMES = 8000  # D10: the per-node table limit until measured on hardware


def musl_installed():
    r = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True)
    return r.returncode == 0 and (pathlib.Path(r.stdout.strip()) / "lib" / "rustlib" / MUSL).is_dir()


def build_musl():
    env = dict(os.environ, CARGO_BUILD_JOBS="6", CC_x86_64_unknown_linux_musl="gcc",
               CFLAGS_x86_64_unknown_linux_musl="-U_FORTIFY_SOURCE -fno-stack-protector -fcf-protection=none")
    r = subprocess.run(["nice", "-n", "15", "cargo", "build", "--release", "--target", MUSL, "--bin", "hams_node_hosts",
                        "--message-format=short"], cwd=CRATE, capture_output=True, text=True, env=env)
    if r.returncode:
        raise RuntimeError(r.stderr)
    out = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version=1"], cwd=CRATE, capture_output=True, text=True)
    return pathlib.Path(json.loads(out.stdout)["target_directory"]) / MUSL / "release" / "hams_node_hosts"


def zst(path, text):
    subprocess.run(["zstd", "-q", "-19", "-f", "-o", str(path)], input=text.encode(), check=True)


def free_udp_port():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.bind((LOOPBACK, 0))
        return s.getsockname()[1]


class Console:
    """The node's serial console on a unix socket: run a command, read until its marker."""

    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        for _ in range(100):
            try:
                self.s.connect(path)
                break
            except OSError:
                time.sleep(0.2)
        else:
            raise RuntimeError("no serial socket")
        self.s.settimeout(1)
        self.n = 0

    def wait_text(self, text, timeout):
        """Read until the boot prints text (GRUB reads the console too: type nothing before the login banner)."""
        buf, end = "", time.time() + timeout
        while text not in buf:
            if time.time() > end:
                raise RuntimeError("no %r on the console: %s" % (text, buf[-300:]))
            try:
                buf += self.s.recv(65536).decode(errors="replace")
            except socket.timeout:
                continue

    def run(self, cmd, timeout=60):
        self.n += 1
        mark = "MK%dEND" % self.n
        self.s.sendall(("\n%s\necho %s$((1))\n" % (cmd, mark.replace("END", "x"))).encode())
        want, buf, end = mark.replace("END", "x") + "1", "", time.time() + timeout
        while time.time() < end:
            try:
                buf += self.s.recv(65536).decode(errors="replace")
            except socket.timeout:
                continue
            if "\n" + want in buf:
                return buf
        raise RuntimeError("console timeout on %r: %s" % (cmd, buf[-500:]))


@unittest.skipUnless(os.environ.get("HAMS_AREDN_IMAGE") and shutil.which("qemu-system-x86_64") and os.access("/dev/kvm", os.R_OK | os.W_OK)
                     and shutil.which("dig") and shutil.which("zstd") and shutil.which("mkfs.ext4", path=SEARCH) and shutil.which("cargo")
                     and shutil.which("gcc") and shutil.which("rustc") and musl_installed(),
                     "needs HAMS_AREDN_IMAGE, qemu, /dev/kvm, dig, zstd, mkfs.ext4, cargo, gcc and the %s rust target" % MUSL)
class ArednNodeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        image = pathlib.Path(os.environ["HAMS_AREDN_IMAGE"])
        if hashlib.sha256(image.read_bytes()).hexdigest() != IMAGE_SHA256:
            raise RuntimeError("HAMS_AREDN_IMAGE is not the pinned AREDN 4.26.10.0 x86-64 image")
        binary = build_musl()
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        w = pathlib.Path(cls.tmp.name)
        data = w / "data"
        (data / "store").mkdir(parents=True)
        shutil.copy(binary, data / "hnh")
        shutil.copy(INITD, data / "initd")
        shutil.copy(UCI, data / "uci")
        zst(data / "store" / "K6BP~hosts.zst",
            "10.0.0.3 gw.k6bp.ham\n10.0.0.1 gw.k6bp.ham\n10.0.0.2 gw.k6bp.ham\n"
            "2001:db8::3 gw.k6bp.ham\n2001:db8::1 gw.k6bp.ham\n2001:db8::2 gw.k6bp.ham\n")
        big = "".join("10.%d.%d.1 h%d.n0big.ham\n" % (i // 250, i % 250, i) + ("2001:db8:b::%x h%d.n0big.ham\n" % (i + 1, i) if i % 10 < 7 else "")
                      for i in range(NAMES))
        zst(data / "big1.zst", big + "10.200.0.1 last.n0big.ham\n")
        zst(data / "big2.zst", big + "10.200.0.2 last.n0big.ham\n")
        data_img = w / "data.img"
        data_img.write_bytes(b"")
        os.truncate(data_img, 48 * 1024 * 1024)
        subprocess.run([shutil.which("mkfs.ext4", path=SEARCH), "-q", "-d", str(data), str(data_img)], check=True)
        disk = w / "disk.img"
        with gzip.open(image, "rb") as src, open(disk, "wb") as dst:
            shutil.copyfileobj(src, dst)
        cls.port = free_udp_port()
        sock = w / "ser.sock"
        cls.qemu = subprocess.Popen(
            ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-m", "512", "-smp", "2", "-display", "none", "-monitor", "none",
             "-serial", "unix:%s,server,nowait" % sock, "-drive", "file=%s,format=raw,if=virtio" % disk,
             "-drive", "file=%s,format=raw,if=virtio,readonly=on" % data_img,
             "-netdev", "user,id=n0,net=192.168.1.0/24,host=192.168.1.2,hostfwd=udp:%s:%d-192.168.1.1:53" % (LOOPBACK, cls.port),
             "-device", "virtio-net-pci,netdev=n0"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        cls.addClassCleanup(cls.qemu.wait)
        cls.addClassCleanup(cls.qemu.terminate)
        cls.con = Console(str(sock))
        cls.con.wait_text("br-lan: port 1(eth0) entered forwarding state", 300)  # the last network line of the boot
        time.sleep(8)
        cls.con.s.sendall(b"\n")
        cls.con.wait_text("EMERGENCY DATA NETWORK", 60)
        time.sleep(2)
        c = cls.con
        c.run("mount -o ro /dev/vdb /mnt && cp /mnt/hnh /usr/sbin/hams_node_hosts && cp /mnt/initd /etc/init.d/hams-node-hosts "
              "&& cp /mnt/uci /etc/config/hams_node_hosts && chmod +x /usr/sbin/hams_node_hosts /etc/init.d/hams-node-hosts "
              "&& mkdir -p /etc/hams/hosts && cp /mnt/store/* /etc/hams/hosts/ && uci set hams_node_hosts.main.enabled=1 "
              "&& uci commit hams_node_hosts")
        # a DHCP lease that must survive every reload
        c.run("echo '9999999999 52:54:00:aa:bb:cc 192.168.1.9 leasehost *' > /tmp/dhcp.leases; /etc/init.d/hams-node-hosts start", timeout=60)
        cls.wait_for("A", "gw.k6bp.ham", "10.0.0.1")
        cls.conf = c.run("cat /tmp/dnsmasq.d/hams-hosts.conf")
        cls.cmdline = c.run("cat /var/etc/dnsmasq.conf.*")
        cls.ten_a = [cls.dig("A", "gw.k6bp.ham") for _ in range(10)]
        cls.ten_aaaa = [cls.dig("AAAA", "gw.k6bp.ham") for _ in range(10)]
        cls.ptr = {a: cls.dig("-x", a) for a in ("10.0.0.1", "10.0.0.2", "10.0.0.3", "2001:db8::1", "2001:db8::2", "2001:db8::3")}
        cls.lease_before = cls.dig("A", "leasehost")
        # the table at the limit, loaded by the real renderer, which signals dnsmasq through the init script
        t0 = time.time()
        cls.load_big("big1")
        cls.wait_for("A", "last.n0big.ham", "10.200.0.1", timeout=120)
        cls.load_time = time.time() - t0
        cls.lease_after = cls.dig("A", "leasehost")
        cls.big_a = cls.dig("A", "h123.n0big.ham")
        cls.big_aaaa = cls.dig("AAAA", "h123.n0big.ham")
        t0 = time.time()
        cls.load_big("big2")
        cls.wait_for("A", "last.n0big.ham", "10.200.0.2", timeout=120)
        cls.reload_time = time.time() - t0
        cls.lease_after2 = cls.dig("A", "leasehost")
        cls.lines = int(re.search(r"^LINES=(\d+)", c.run("echo LINES=$(wc -l < /var/run/hams/hosts.d/hosts)"), re.M).group(1))

    @classmethod
    def load_big(cls, name):
        cls.con.run("cp /mnt/%s.zst /etc/hams/hosts/N0BIG~hosts.zst && hams_node_hosts run --store /etc/hams/hosts "
                    "--out /var/run/hams/hosts.d --mode kernel --once" % name, timeout=120)

    @classmethod
    def dig(cls, *args):
        r = subprocess.run(["dig", "+short", "+tries=1", "+time=3", "@" + LOOPBACK, "-p", str(cls.port), *args], capture_output=True, text=True)
        return " ".join(r.stdout.split())

    @classmethod
    def wait_for(cls, rtype, name, want, timeout=60):
        end = time.time() + timeout
        while want not in cls.dig(rtype, name).split():
            if time.time() > end:
                raise RuntimeError("%s %s never answered %s" % (rtype, name, want))
            time.sleep(0.1)

    def test_the_init_script_wrote_the_lines_into_the_conf_dir_the_node_reads(self):
        self.assertIn("addn-hosts=/var/run/hams/hosts.d", self.conf)
        self.assertIn("no-round-robin", self.conf)
        self.assertIn("conf-dir=/tmp/dnsmasq.d", self.cmdline)

    def test_filter_aaaa_does_not_hide_the_hosts_file_aaaa(self):
        # decides D5's IPv6 question: AREDN's own dnsmasq 2.93 answers hosts-file AAAA, so an AREDN node serves the table over IPv6 too
        self.assertEqual(set(self.ten_aaaa), {"2001:db8::1 2001:db8::2 2001:db8::3"})

    def test_no_round_robin_all_addresses_in_one_stable_order_ten_times(self):
        self.assertEqual(set(self.ten_a), {"10.0.0.1 10.0.0.2 10.0.0.3"})

    def test_reverse_dns_of_every_address_on_the_aredn_build(self):
        for a, ptr in self.ptr.items():
            self.assertEqual(ptr, "gw.k6bp.ham.", a)

    def test_the_reload_keeps_the_dhcp_lease_and_the_big_table_answers(self):
        self.assertEqual(self.lease_before, "192.168.1.9")
        self.assertEqual(self.lease_after, "192.168.1.9")
        self.assertEqual(self.lease_after2, "192.168.1.9")
        self.assertEqual(self.big_a, "10.0.123.1")
        self.assertEqual(self.big_aaaa, "2001:db8:b::7c")

    def test_reload_time_at_the_node_limit_is_recorded_and_bounded(self):
        # recorded on the dev box (KVM, 2 vCPU): see the test output; a real MIPS node is slower by an unmeasured factor (to-do 6)
        print("aredn: %d names, %d lines; first load %.1f s, change %.1f s" % (NAMES, self.lines, self.load_time, self.reload_time),
              file=sys.stderr)
        self.assertGreater(self.lines, 13000)
        self.assertLess(self.reload_time, 30)


if __name__ == "__main__":
    unittest.main()
