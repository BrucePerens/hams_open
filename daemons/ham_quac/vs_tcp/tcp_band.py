#!/usr/bin/env python3
"""Measurement only: one real HTTP fetch (curl, Linux TCP) over an emulated half-duplex band. No radio, no root.

    unshare -Urn python3 -I tcp_band.py BPS LOSS_PERCENT BODY_BYTES SEED

Two network namespaces, a tun device in each, and this process as the air between them. Same band rules as tests/vs_bcast.rs:
one end transmits at a time (ideal carrier sense, so no collisions), 0.3 s to turn round, a transmission lasts at most 30 s of
airtime when the other end is waiting, each packet is lost on its own with the given chance, airtime counts IP headers.
Prints one JSON line."""
import collections, fcntl, json, os, random, select, socket, struct, subprocess, sys, time

TURN = 0.3
MTU = 1228  # the same 1200-byte UDP payload ceiling QUAC has
QUEUE = 50  # packets a station's modem holds; more are dropped


def tun(name, addr, peer):
    fd = os.open("/dev/net/tun", os.O_RDWR | os.O_NONBLOCK)
    fcntl.ioctl(fd, 0x400454CA, struct.pack("16sH22x", name.encode(), 0x1001))  # TUNSETIFF, IFF_TUN | IFF_NO_PI
    subprocess.run(["ip", "addr", "add", addr, "peer", peer, "dev", name], check=True)
    subprocess.run(["ip", "link", "set", name, "mtu", str(MTU), "up"], check=True)
    return fd


def serve(sock, body):
    s = socket.socket()
    s.bind(("10.9.0.2", 80))
    s.listen()
    sock.send(b"r")
    while True:
        c, _ = s.accept()
        got = b""
        while b"\r\n\r\n" not in got:
            d = c.recv(4096)
            if not d:
                break
            got += d
        head = ("HTTP/1.1 200 OK\r\nServer: nginx\r\nDate: Fri, 25 Dec 2026 00:00:00 GMT\r\n"
                "Content-Type: application/octet-stream\r\nContent-Length: %d\r\nConnection: close\r\n\r\n" % body)
        c.sendall(head.encode() + bytes(i % 251 for i in range(body)))
        c.close()


def main():
    bps, loss, body, seed = (int(a) for a in sys.argv[1:5])
    rng = random.Random(seed)
    here, there = socket.socketpair()
    child = os.fork()
    if child == 0:
        os.unshare(os.CLONE_NEWNET)
        fd = tun("band1", "10.9.0.2", "10.9.0.1")
        socket.send_fds(there, [b"f"], [fd])
        serve(there, body)
    _, fds, _, _ = socket.recv_fds(here, 1, 1)
    here.recv(1)
    ends = [tun("band0", "10.9.0.1", "10.9.0.2"), fds[0]]
    queues = [collections.deque(), collections.deque()]
    stats = {"bytes": 0, "turns": 0, "packets": 0, "lost": 0, "dropped": 0}

    def drain(timeout):
        for fd in select.select(ends, [], [], timeout)[0]:
            i = ends.index(fd)
            while True:
                try:
                    p = os.read(fd, 2048)
                except BlockingIOError:
                    break
                if p[0] >> 4 != 4:
                    continue
                if len(queues[i]) >= QUEUE:
                    stats["dropped"] += 1
                else:
                    queues[i].append(p)

    start = time.monotonic()
    curl = subprocess.Popen(["curl", "-s", "--max-time", "14400", "-o", "/dev/null", "-w", "%{size_download}",
                             "http://10.9.0.2/bcast/000102030405060708090a0b0c0d0e0f/42"], stdout=subprocess.PIPE)
    last, clock, done, quiet_since = None, time.monotonic(), None, None
    while True:
        if done is None and curl.poll() is not None:
            done = time.monotonic() - start
        drain(0.02)
        who = [i for i in (0, 1) if queues[i]]
        if not who:
            if done is not None:
                quiet_since = quiet_since or time.monotonic()
                if time.monotonic() - quiet_since > 5:
                    break
            continue
        quiet_since = None
        i = (1 - last) if last is not None and (1 - last) in who else who[0]
        clock = max(clock, time.monotonic())
        if last is not None and last != i:
            stats["turns"] += 1
            clock += TURN
        last = i
        burst = 0.0
        while queues[i] and not (burst >= 30 and queues[1 - i]):
            p = queues[i].popleft()
            air = len(p) * 8 / bps
            burst += air
            clock += air
            while (left := clock - time.monotonic()) > 0:
                drain(min(left, 0.2))
            stats["bytes"] += len(p)
            stats["packets"] += 1
            if rng.random() * 100 < loss:
                stats["lost"] += 1
            else:
                os.write(ends[1 - i], p)
    got = int(curl.stdout.read() or 0)
    os.kill(child, 9)
    print(json.dumps({"bps": bps, "loss": loss, "body": body, "seed": seed, "ok": got == body and curl.returncode == 0,
                      "airtime": round(stats["bytes"] * 8 / bps, 1), "time": round(done, 1), **stats}), flush=True)


main()
