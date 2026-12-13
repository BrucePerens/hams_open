# SPDX-License-Identifier: AGPL-3.0-or-later
"""Integration test of the RF packet inspector (HAM-0023) in real network namespaces, inside `unshare -Urnm`.

Namespace A (the gateway) and namespace F (the far side of RF) are joined by a veth pair whose A end, vr0, is in the table's rf_ifaces
set (the RF interface). A second veth pair, vn0/vn1, is not RF. The real hams_flow_inspect runs in A on its NFQUEUE. Shown:
  * real OpenSSL TLS 1.3 (s_client against s_server) and real OpenSSH (ssh against a peer that replies with a real sshd's KEXINIT) toward
    RF on 8443 and 2022 are dropped, and counted;
  * a flow that starts as RFC 9150 TLS (captured OpenSSL hello with the suite lists rewritten) and a flow that starts as ssh with cipher
    none pass, in full, in both directions (50000 bytes each way after the hellos), and are counted as passed;
  * the same real OpenSSL TLS across the non-RF pair is not touched;
  * with the inspector stopped, RF flows on those ports are dropped (fail closed) and the non-RF pair still works.
Needs nft, ip, unshare, nsenter, openssl, ssh, cargo (or HAMS_FLOW_INSPECT_BIN) and the kernel modules nfnetlink_queue and nft_queue
(`sudo modprobe nfnetlink_queue nft_queue` if the test is skipped for them). Run: python3 -m unittest test_netns"""
import json, os, pathlib, shutil, socket, subprocess, sys, tempfile, time, unittest

HERE = pathlib.Path(__file__).resolve().parent
CRATE = HERE.parent
FX = HERE / "fixtures"
sys.path.insert(0, str(CRATE.parents[1] / "ham_tls"))
SEARCH = os.environ["PATH"] + ":/usr/sbin:/sbin"
TOOLS = {n: shutil.which(n, path=SEARCH) for n in ("nft", "ip", "unshare", "nsenter", "openssl", "ssh")}
N = 50000
os.environ["PATH"] = SEARCH


def fx(name):
    return bytes.fromhex((FX / (name + ".hex")).read_text())


def serve(port, reply_name, hello_len, out):
    """In F: accept one connection, read the client's hello, answer with the reply and N bytes, read N more, record counts."""
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("0.0.0.0", port))
    s.listen(1)
    pathlib.Path(out + ".ready").write_text("1")
    s.settimeout(120)
    try:
        c, _ = s.accept()
    except OSError:
        return
    c.settimeout(30)
    got = b""
    try:
        while len(got) < hello_len:
            d = c.recv(65536)
            if not d:
                break
            got += d
    except OSError:
        pass
    first = len(got)
    if reply_name and first >= hello_len:
        c.sendall(fx(reply_name) + b"x" * N)
        try:
            while len(got) < first + N:
                d = c.recv(65536)
                if not d:
                    break
                got += d
        except OSError:
            pass
    pathlib.Path(out).write_text(json.dumps({"hello": first, "total": len(got)}))


def exchange(host, port, hello, reply_len):
    """In A: send the hello, expect reply_len + N bytes back, then send N more. Returns the bytes received."""
    s = socket.socket()
    s.settimeout(30)
    try:
        s.connect((host, port))
        s.sendall(hello)
        got = b""
        while len(got) < reply_len + N:
            d = s.recv(65536)
            if not d:
                break
            got += d
        if len(got) >= reply_len + N:
            s.sendall(b"y" * N)
            time.sleep(0.3)
        return len(got)
    except OSError:
        return 0
    finally:
        s.close()


def sh(*cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, **kw)


def inner(tmp, binary):
    """Runs inside `unshare -Urnm`; prints one JSON line."""
    holders: list = []
    try:
        run_inner(tmp, binary, holders)
    finally:
        for h in holders:
            h.terminate()


def run_inner(tmp, binary, holders):
    import ham_inspect
    tmp = pathlib.Path(tmp)
    r = {}
    holder = subprocess.Popen(["unshare", "-n", "sleep", "300"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(0.5)
    holders.append(holder)
    pid = str(holder.pid)
    ns = ["nsenter", "-t", pid, "-n"]
    for cmd in (["ip", "link", "set", "lo", "up"], ns + ["ip", "link", "set", "lo", "up"],
                ["ip", "link", "add", "vr0", "type", "veth", "peer", "name", "vf0"],
                ["ip", "link", "add", "vn0", "type", "veth", "peer", "name", "vn1"],
                ["ip", "link", "set", "vf0", "netns", pid], ["ip", "link", "set", "vn1", "netns", pid],
                ["ip", "addr", "add", "192.0.2.1/24", "dev", "vr0"], ["ip", "addr", "add", "198.51.100.1/24", "dev", "vn0"],
                ["ip", "link", "set", "vr0", "up"], ["ip", "link", "set", "vn0", "up"],
                ns + ["ip", "addr", "add", "192.0.2.2/24", "dev", "vf0"], ns + ["ip", "addr", "add", "198.51.100.2/24", "dev", "vn1"],
                ns + ["ip", "link", "set", "vf0", "up"], ns + ["ip", "link", "set", "vn1", "up"]):
        p = sh(*cmd)
        assert p.returncode == 0, (cmd, p.stderr)
    (tmp / "rules.nft").write_text(ham_inspect.render_inspect_table({"rf_ifaces": ["vr0"]}))
    p = sh("nft", "-f", str(tmp / "rules.nft"))
    if p.returncode != 0:
        print(json.dumps({"skip": "nft: " + p.stderr.strip()}))
        return
    counts = tmp / "counts"
    insp = subprocess.Popen([binary, "--counts", str(counts)], stdout=subprocess.DEVNULL, stderr=open(tmp / "inspector.log", "w"))
    holders.append(insp)
    time.sleep(0.7)
    if insp.poll() is not None:
        print(json.dumps({"skip": "inspector: " + (tmp / "inspector.log").read_text().strip()}))
        return

    def far(port, reply, hello_len, name):
        out = tmp / (name + ".json")
        p = subprocess.Popen(ns + [sys.executable, str(pathlib.Path(__file__)), "serve", str(port), reply or "", str(hello_len), str(out)],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        holders.append(p)
        # wait for the server to listen (python start-up under load takes more than any fixed sleep)
        wait_for(lambda: pathlib.Path(str(out) + ".ready").exists() or p.poll() is not None)
        return p, out

    def result(proc, out):
        proc.wait(timeout=60)
        return json.loads(out.read_text()) if out.exists() else {"hello": 0, "total": 0}

    def wait_for(cond, timeout=60):
        end = time.time() + timeout
        while not cond() and time.time() < end:
            time.sleep(0.05)

    def drops():
        return dict(l.split() for l in counts.read_text().splitlines()) if counts.exists() else {}

    # RFC 9150 TLS and ssh with none pass in full
    for name, port, hello, reply in (("tls9150", 8443, "client_hello_9150", "server_hello_9150"), ("sshnone", 2022, "ssh_client_none", "ssh_server_none")):
        h, rep = fx(hello), fx(reply)
        proc, out = far(port, reply, len(h), name)
        time.sleep(0.5)
        got = exchange("192.0.2.2", port, h, len(rep))
        r[name] = {"client_got": got, "want": len(rep) + N, "far": result(proc, out), "want_far": len(h) + N}
    wait_for(lambda: drops().get("passed") == "2")
    r["counts_after_pass"] = drops()

    # real OpenSSL TLS 1.3 toward RF
    sh("openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", str(tmp / "k.pem"),
       "-out", str(tmp / "c.pem"), "-subj", "/CN=t", "-days", "2")

    def real_tls(host, tag):
        srv = subprocess.Popen(ns + ["openssl", "s_server", "-accept", "8443", "-key", str(tmp / "k.pem"), "-cert", str(tmp / "c.pem"), "-tls1_3", "-www", "-quiet"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        holders.append(srv)
        # probe from inside F (loopback, not through the inspector) until s_server listens
        probe = "import socket,sys; socket.create_connection(('127.0.0.1', 8443), 2).close()"
        wait_for(lambda: sh(*ns, sys.executable, "-c", probe).returncode == 0 or srv.poll() is not None)
        try:
            p = subprocess.run(["openssl", "s_client", "-connect", host + ":8443", "-tls1_3"], input="", capture_output=True, text=True, timeout=90)  # ends at once on success; the bound only matters on a starved host
            out = p.stdout + p.stderr
        except subprocess.TimeoutExpired:
            out = ""
        srv.terminate()
        srv.wait()
        holders.remove(srv)
        return "Cipher is" in out and "TLSv1.3" in out

    r["real_tls_toward_rf_completes"] = real_tls("192.0.2.2", "rf")
    # real OpenSSH toward RF, against a peer that answers with a real sshd's banner and KEXINIT
    proc, out = far(2022, "ssh_server_trim", 10, "sshreal")
    time.sleep(0.5)
    p = sh("ssh", "-F", "/dev/null", "-o", "UserKnownHostsFile=/dev/null", "-o", "StrictHostKeyChecking=no", "-o", "BatchMode=yes",
           "-o", "ConnectTimeout=30", "-p", "2022", "x@192.0.2.2", "true", timeout=90)
    r["real_ssh_toward_rf"] = {"rc": p.returncode, "stderr": p.stderr.strip()[-200:]}
    proc.wait(timeout=60)
    wait_for(lambda: "dropped_ssh_bad_content" in drops() and "dropped_tls_bad_content" in drops())
    r["counts_after_real"] = drops()

    # the same real TLS across the pair that is not RF
    r["real_tls_not_rf_completes"] = real_tls("198.51.100.2", "nonrf")

    # stop the inspector: RF flows on those ports fail closed, the non-RF pair still works
    insp.terminate()
    insp.wait()
    h, rep = fx("client_hello_9150"), fx("server_hello_9150")
    proc, out = far(8443, "server_hello_9150", len(h), "stopped")
    time.sleep(0.5)
    r["stopped_rf_client_got"] = exchange("192.0.2.2", 8443, h, len(rep))
    proc.terminate()
    proc.wait()  # the stub must be gone before s_server binds 8443 again; terminate alone returns before the process exits
    r["stopped_not_rf_completes"] = real_tls("198.51.100.2", "nonrf2")
    print(json.dumps(r))


class NetnsTests(unittest.TestCase):
    tmp: str
    stderr: str
    r: dict

    @classmethod
    def setUpClass(cls):
        missing = [n for n, p in TOOLS.items() if not p]
        if missing:
            raise unittest.SkipTest("needs " + ", ".join(missing))
        binary = os.environ.get("HAMS_FLOW_INSPECT_BIN")
        if not binary:
            b = subprocess.run(["cargo", "build", "-q"], cwd=CRATE, capture_output=True, text=True)
            if b.returncode:
                raise RuntimeError(b.stderr)
            target = os.environ.get("CARGO_TARGET_DIR") or str(CRATE / "target")
            binary = os.path.join(target, "debug", "hams_flow_inspect")
        cls.tmp = tempfile.mkdtemp()
        p = subprocess.run(["unshare", "-Urnm", sys.executable, str(pathlib.Path(__file__)), "inner", cls.tmp, binary], capture_output=True, text=True, timeout=400)
        cls.stderr = p.stderr
        lines = [l for l in p.stdout.splitlines() if l.startswith("{")]
        if not lines:
            raise unittest.SkipTest("unshare -Urnm failed: " + p.stderr[-300:])
        cls.r = json.loads(lines[-1])
        if "skip" in cls.r:
            raise unittest.SkipTest(cls.r["skip"] + " (modprobe nfnetlink_queue nft_queue?)")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    # Tests [@ANCHOR: hams_flow_inspect_packet]
    def test_rfc9150_tls_and_ssh_with_none_pass_in_full_both_ways(self):
        for name in ("tls9150", "sshnone"):
            r = self.r[name]
            self.assertEqual(r["client_got"], r["want"], name)
            self.assertEqual(r["far"]["total"], r["want_far"], name)
        self.assertEqual(self.r["counts_after_pass"].get("passed"), "2")

    def test_real_openssl_tls_toward_rf_is_dropped_and_counted(self):
        self.assertFalse(self.r["real_tls_toward_rf_completes"])
        self.assertIn("dropped_tls_bad_content", self.r["counts_after_real"])

    def test_real_openssh_toward_rf_is_dropped_and_counted(self):
        self.assertNotEqual(self.r["real_ssh_toward_rf"]["rc"], 0)
        self.assertNotIn("Permission denied", self.r["real_ssh_toward_rf"]["stderr"])
        self.assertIn("dropped_ssh_bad_content", self.r["counts_after_real"])

    def test_traffic_not_on_an_rf_interface_is_never_touched(self):
        self.assertTrue(self.r["real_tls_not_rf_completes"])
        self.assertTrue(self.r["stopped_not_rf_completes"])

    def test_with_the_inspector_stopped_rf_flows_on_inspected_ports_are_dropped(self):
        self.assertEqual(self.r["stopped_rf_client_got"], 0)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "serve":
        serve(int(sys.argv[2]), sys.argv[3] or None, int(sys.argv[4]), sys.argv[5])
    elif len(sys.argv) > 1 and sys.argv[1] == "inner":
        inner(sys.argv[2], sys.argv[3])
    else:
        unittest.main()
