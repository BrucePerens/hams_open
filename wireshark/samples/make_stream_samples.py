#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Writes the two TCP sample captures: our none-cipher Dropbear (HAM-0004) and integrity-only TLS 1.3 (HAM-0005, OpenSSL's s_server and
s_client with TLS_SHA256_SHA256). Both run on loopback behind a recording forwarder; the captured bytes are rewritten as ports 2022 and 8443.

usage: make_stream_samples.py DROPBEAR_BIN_DIR OUT_DIR      (DROPBEAR_BIN_DIR is the output of openwrt/hams-ssh/build_hams_dropbear.sh)
"""
import os
import pathlib
import select
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

LOOPBACK = "127.0.0.1"  # burn-ignore-self-hosted-server: this script starts the servers itself on loopback


# [@ANCHOR: wireshark_samples_free_port]
# Verified by [@ANCHOR: test_wireshark_stream_samples_regenerate]
def free_port():
    with socket.socket() as s:
        s.bind((LOOPBACK, 0))
        return s.getsockname()[1]


# [@ANCHOR: wireshark_samples_forward]
# Verified by [@ANCHOR: test_wireshark_stream_samples_regenerate]
def forward(server_port, chunks):
    """Accept one connection, pass it to server_port and record (from_client, bytes) in order. Returns the listening port and the thread."""
    listener = socket.socket()
    listener.bind((LOOPBACK, 0))
    listener.listen(1)

    def run():
        client = listener.accept()[0]
        for _ in range(100):
            try:
                server = socket.create_connection((LOOPBACK, server_port), timeout=30)
                break
            except ConnectionRefusedError:
                time.sleep(0.05)
        peers = {client: (server, True), server: (client, False)}
        while peers:
            for sock in select.select(list(peers), [], [], 30)[0]:
                if sock not in peers:
                    continue
                other, from_client = peers[sock]
                # an endpoint that exits with unread data resets instead of closing; both mean that side is done
                try:
                    data = sock.recv(1400)
                except ConnectionResetError:
                    data = b""
                if not data:
                    del peers[sock]
                    try:
                        other.shutdown(socket.SHUT_WR)
                    except OSError:
                        peers.pop(other, None)
                    continue
                chunks.append((from_client, data))
                try:
                    other.sendall(data)
                except (BrokenPipeError, ConnectionResetError) as error:
                    # it left; the capture keeps what was sent to it, and its own socket reports the end
                    print(f"forward: an endpoint left before its last bytes: {error}", file=sys.stderr)
        client.close()
        server.close()
        listener.close()

    thread = threading.Thread(target=run, daemon=True)
    thread.start()
    return listener.getsockname()[1], thread


# [@ANCHOR: wireshark_samples_block]
# Verified by [@ANCHOR: test_wireshark_stream_samples_regenerate]
def block(kind, body):
    body += b"\0" * (-len(body) % 4)
    return struct.pack("<II", kind, len(body) + 12) + body + struct.pack("<I", len(body) + 12)


# [@ANCHOR: wireshark_samples_write_pcapng]
# Verified by [@ANCHOR: test_wireshark_stream_samples_regenerate]
def write_pcapng(path, port, interface, chunks):
    name = interface.encode()
    out = block(0x0A0D0D0A, struct.pack("<IHHq", 0x1A2B3C4D, 1, 0, -1))
    out += block(1, struct.pack("<HHI", 101, 0, 0) + struct.pack("<HH", 2, len(name)) + name + b"\0" * (-len(name) % 4) + b"\0" * 4)
    seq = {True: 1000, False: 5000}
    when = 1_800_000_000_000_000

    def packet(from_client, flags, data):
        nonlocal out, when
        src, dst, sport, dport = (1, 2, 50000, port) if from_client else (2, 1, port, 50000)
        ip = struct.pack(">BBHHHBBH4B4B", 0x45, 0, 40 + len(data), 0, 0, 64, 6, 0, 10, 0, 0, src, 10, 0, 0, dst)
        total = sum(struct.unpack(">10H", ip))
        while total > 0xFFFF:
            total = (total & 0xFFFF) + (total >> 16)
        ip = ip[:10] + struct.pack(">H", ~total & 0xFFFF) + ip[12:]
        tcp = struct.pack(">HHIIBBHHH", sport, dport, seq[from_client], seq[not from_client] if flags & 0x10 else 0, 0x50, flags, 65535, 0, 0)
        frame = ip + tcp + data
        when += 100_000
        out += block(6, struct.pack("<IIIII", 0, when >> 32, when & 0xFFFFFFFF, len(frame), len(frame)) + frame)
        seq[from_client] += len(data) + (1 if flags & 3 else 0)

    packet(True, 0x02, b"")
    packet(False, 0x12, b"")
    packet(True, 0x10, b"")
    for from_client, data in chunks:
        packet(from_client, 0x18, data)
    pathlib.Path(path).write_bytes(out)


# [@ANCHOR: wireshark_samples_ssh]
# Verified by [@ANCHOR: test_wireshark_stream_samples_regenerate]
def ssh(bin_dir, out):
    # Dropbear refuses a key directory under a world-writable path, so the work directory is under $HOME
    base = pathlib.Path(tempfile.mkdtemp(prefix="hams-ssh-capture-", dir=pathlib.Path.home()))
    try:
        (base / "keys").mkdir(mode=0o700)
        for name in ("host", "user"):
            subprocess.run([bin_dir / "hams-dropbearkey", "-t", "ecdsa", "-s", "256", "-f", base / name], check=True, capture_output=True)
        (base / "cert.pem").write_text("-----BEGIN CERTIFICATE-----\nAAAAAAAA\n-----END CERTIFICATE-----\n")
        # the certificate check is a stub: the capture is about the wire, not the check
        (base / "check").write_text("#!/bin/sh\ncat >/dev/null\n")
        (base / "check").chmod(0o755)
        env = {**os.environ, "HOME": str(base), "HAMS_SSH_CERT_FILE": str(base / "cert.pem"), "HAMS_SSH_CERT_CHECK": str(base / "check")}
        port = free_port()
        server = subprocess.Popen(
            [bin_dir / "hams-dropbear", "-F", "-E", "-s", "-w", "-j", "-k", "-r", base / "host", "-p", f"{LOOPBACK}:{port}", "-D", base / "keys"],
            env={**env, "HAMS_SSH_CALL": "W1AW"}, stderr=subprocess.DEVNULL)
        try:
            chunks = []
            time.sleep(0.5)
            listen, thread = forward(port, chunks)
            subprocess.run([bin_dir / "hams-dbclient", "-i", base / "user", "-p", str(listen), "-c", "none", "-m", "hmac-sha2-256",
                            os.environ.get("USER", "root") + "@" + LOOPBACK, "echo CQ de K1ABC"], env={**env, "HAMS_SSH_CALL": "K1ABC"}, check=True, capture_output=True, timeout=60)
            thread.join(10)
        finally:
            server.terminate()
            server.wait()
        write_pcapng(out / "ssh-none.pcapng", 2022, "K1ABC-W1AW", chunks)
    finally:
        shutil.rmtree(base)


# [@ANCHOR: wireshark_samples_tls]
# Verified by [@ANCHOR: test_wireshark_stream_samples_regenerate]
def tls(out):
    with tempfile.TemporaryDirectory() as tmp:
        key, cert = f"{tmp}/key.pem", f"{tmp}/cert.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "3650",
                        "-subj", "/CN=w1xyz.ham", "-keyout", key, "-out", cert], check=True, capture_output=True)
        common = ["-tls1_3", "-ciphersuites", "TLS_SHA256_SHA256", "-cipher", "ALL:eNULL:@SECLEVEL=0", "-quiet"]
        port = free_port()
        server = subprocess.Popen(["openssl", "s_server", "-accept", f"{LOOPBACK}:{port}", "-cert", cert, "-key", key, "-num_tickets", "0", *common],
                                  stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            chunks = []
            time.sleep(0.5)
            listen, thread = forward(port, chunks)
            client = subprocess.Popen(["openssl", "s_client", "-connect", f"{LOOPBACK}:{listen}", *common],
                                      stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(0.5)
            client.stdin.write(b"GET /cq HTTP/1.1\r\nHost: w1xyz.ham\r\n\r\n")
            client.stdin.flush()
            time.sleep(0.5)
            server.stdin.write(b"HTTP/1.1 200 OK\r\n\r\n73 from W1XYZ\n")
            server.stdin.flush()
            time.sleep(0.5)
            client.terminate()
            client.wait()
            thread.join(10)
        finally:
            server.terminate()
            server.wait()
        write_pcapng(out / "tls-integrity.pcapng", 8443, "K1ABC-W1XYZ", chunks)


if __name__ == "__main__":
    out_dir = pathlib.Path(sys.argv[2])
    ssh(pathlib.Path(sys.argv[1]).resolve(), out_dir)
    tls(out_dir)
