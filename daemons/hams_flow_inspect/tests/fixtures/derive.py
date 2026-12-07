"""Derives the fixtures the tests read from the raw captures made by capture.py (OpenSSL 3.5 s_client/s_server, OpenSSH 10.0 ssh/sshd).
The raw captures (client_hello_openssl, server_hello_openssl, ssh_client from capture.py; ssh_server from a throwaway sshd -D on loopback) are committed beside the derived files.
Run: python3 -I derive.py   (writes the *_trim.hex captures and the *_9150 / *_none variants next to it)."""
import pathlib, struct
here = pathlib.Path(__file__).resolve().parent
def rd(n): return bytes.fromhex((here / (n + ".hex")).read_text())
def wr(n, b): (here / (n + ".hex")).write_text(b.hex() + "\n")

# TLS ClientHello: keep the first record; the same record with the suite list replaced by the two RFC 9150 suites
ch = rd("client_hello_openssl"); rec = 5 + struct.unpack(">H", ch[3:5])[0]; ch = ch[:rec]
wr("client_hello_trim", ch)
sid = ch[43]; at = 44 + sid; n = struct.unpack(">H", ch[at:at+2])[0]
new = ch[:at] + struct.pack(">H", 4) + bytes.fromhex("c0b4c0b5") + ch[at+2+n:]
d = len(new) - len(ch)
new = new[:3] + struct.pack(">H", struct.unpack(">H", new[3:5])[0] + d) + new[5:]
hl = int.from_bytes(new[6:9], "big") + d
new = new[:6] + hl.to_bytes(3, "big") + new[9:]
wr("client_hello_9150", new)
# a TLS 1.2 NULL-SHA256 suite (0x003b) alone
wr("client_hello_null_sha256", new.replace(bytes.fromhex("c0b4c0b5"), bytes.fromhex("003b003b"), 1))

# TLS ServerHello: first record; selected suite replaced by 0xC0B4
sh = rd("server_hello_openssl"); rec = 5 + struct.unpack(">H", sh[3:5])[0]; sh = sh[:rec]
wr("server_hello_trim", sh)
sid = sh[43]; at = 44 + sid
wr("server_hello_9150", sh[:at] + bytes.fromhex("c0b4") + sh[at+2:])

# ssh: banner plus the first binary packet (KEXINIT), and a variant whose two cipher lists are "none"
def first_packet(b):
    nl = b.index(b"\n") + 1; n = struct.unpack(">I", b[nl:nl+4])[0]
    return b[:nl], b[nl+4:nl+4+n]
def none_variant(banner, payload):
    pad = payload[0]; body = payload[1:len(payload)-pad]  # msg type, cookie, lists, first_kex_follows, reserved
    at = 1 + 16; lists = []
    for _ in range(10):
        l = struct.unpack(">I", body[at:at+4])[0]; lists.append((at, l)); at += 4 + l
    out = bytearray(body[:17]); end = at
    for i, (a, l) in enumerate(lists):
        item = body[a:a+4+l]
        out += struct.pack(">I", 4) + b"none" if i in (2, 3) else item
    out += body[end:]
    pad = 8 - ((len(out) + 5) % 8)
    pad += 8 if pad < 4 else 0
    p = bytes([pad]) + bytes(out) + bytes(pad)
    return banner + struct.pack(">I", len(p)) + p
for who in ("client", "server"):
    raw = rd("ssh_" + who); banner, payload = first_packet(raw)
    wr("ssh_%s_trim" % who, banner + struct.pack(">I", len(payload)) + payload)
    wr("ssh_%s_none" % who, none_variant(banner, payload))
