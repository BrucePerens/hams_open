# SPDX-License-Identifier: GPL-2.0-or-later
"""A recording TCP proxy for the hams-ssh tests (run as a script inside the test network namespace):
test_tap_proxy.py LISTEN_PORT TARGET_PORT LOG_PREFIX [--flip-s2c TEXT]
Copies one connection both ways, writes the client-to-server bytes to LOG_PREFIX.c2s and the server-to-client bytes to LOG_PREFIX.s2c, and, with --flip-s2c,
changes the first byte of the first TEXT it sees travelling server-to-client (one bit), which is what an attacker on the air could do."""

import socket
import sys
import threading

LOOPBACK = "127.0.0.1"  # burn-ignore-self-hosted-server: the tap and the server it forwards to run in the same test namespace


def pipe(src, dst, log, flip):
    done = False
    while True:
        data = src.recv(65536)
        if not data:
            break
        if flip and not done and flip in data:
            at = data.index(flip)
            data = data[:at] + bytes([data[at] ^ 1]) + data[at + 1:]
            done = True
        log.write(data)
        log.flush()
        dst.sendall(data)
    try:
        dst.shutdown(socket.SHUT_WR)
    except OSError as error:
        sys.stderr.write("tap: peer already closed: %s\n" % error)


def main(argv):
    listen_port, target_port, prefix = int(argv[1]), int(argv[2]), argv[3]
    flip = argv[5].encode() if len(argv) > 5 and argv[4] == "--flip-s2c" else None
    server = socket.socket()
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind((LOOPBACK, listen_port))
    server.listen(1)
    client, _ = server.accept()
    upstream = socket.create_connection((LOOPBACK, target_port))
    with open(prefix + ".c2s", "wb") as c2s, open(prefix + ".s2c", "wb") as s2c:
        a = threading.Thread(target=pipe, args=(client, upstream, c2s, None))
        b = threading.Thread(target=pipe, args=(upstream, client, s2c, flip))
        a.start()
        b.start()
        a.join()
        b.join()


if __name__ == "__main__":
    main(sys.argv)
