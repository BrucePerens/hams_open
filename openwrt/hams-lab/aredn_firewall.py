#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""What an AREDN node's firewall lets through to a relay, and what to add (design note hams-net-reliable-broadcast, section 4).

Reads an OpenWrt UCI firewall file (AREDN keeps the stock one at /etc/config.mesh/firewall on the node; the 4.26.10.0
copy is in tests/data) and answers two questions for traffic that arrives from the mesh:

* the relay runs ON the node: is the port accepted at the node itself (zone `input` or an ACCEPT rule)?
* the relay runs on a host BEHIND the node (the node's `lan` zone): is the port forwarded to it (a `forwarding` from the mesh
  zone to lan, or a `redirect` that matches)?

  aredn_firewall.py /etc/config.mesh/firewall --udp 8444 --tcp 8444 [--behind 10.1.2.3] [--zones wifi dtdlink vpn]

prints OK or the UCI commands that make it so. Reading findings (stock 4.26.10.0): zone `wifi` input is REJECT and only
TCP 2222, 8080, 80, 23, 9623 and UDP 161, 6696 are accepted, so a relay on the node needs a rule per port; there is no
forwarding wifi -> lan, so a relay behind the node needs a port forward (`redirect`, DNAT) per port; lan -> wifi is
forwarded, so the relay's own outgoing SUB, fetches and replies need nothing. Which zones the mesh arrives on depends on the
link: RF is `wifi`, node-to-node cable `dtdlink`, tunnels `vpn`. Whether a UDP flow's reply passes without a rule (connection
tracking) is not modelled; the probe (`hams_net_probe`) records that on a real node.
"""

import argparse
import sys

MESH_ZONES = ("wifi", "dtdlink", "vpn")


def parse_uci(text):
    """[(type, name or None, {option: value or [values]})] from UCI text. Values are unquoted; `list` keys give lists."""
    out = []
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or line.startswith("<"):
            continue
        parts = line.replace("\t", " ").split(None, 2)
        if parts[0] == "config":
            rest = (parts[1:] + [""])[:2]
            out.append((rest[0], rest[1].strip("'\"") or None, {}))
        elif parts[0] in ("option", "list") and out and len(parts) == 3:
            val = parts[2].strip().strip("'\"")
            opts = out[-1][2]
            if parts[0] == "list":
                opts.setdefault(parts[1], []).append(val)
            else:
                opts[parts[1]] = val
    return out


def _in_ports(spec, port):
    for item in str(spec).replace(",", " ").split():
        lo, _, hi = item.partition("-")
        if int(lo) <= port <= int(hi or lo):
            return True
    return False


class Firewall:
    def __init__(self, text):
        sections = parse_uci(text)
        self.zones = {o["name"]: o for t, _, o in sections if t == "zone" and "name" in o}
        self.forwardings = {(o.get("src"), o.get("dest")) for t, _, o in sections if t == "forwarding"}
        self.rules = [o for t, _, o in sections if t == "rule"]
        self.redirects = [o for t, _, o in sections if t == "redirect"]

    def accepts_at_node(self, zone, proto, port):
        """True when traffic from `zone` to the node's own `proto` port is accepted."""
        z = self.zones.get(zone)
        if z is None:
            return False
        if z.get("input", "").upper() == "ACCEPT":
            return True
        for r in self.rules:
            if (r.get("src") == zone and "dest" not in r and r.get("target", "").upper() == "ACCEPT"
                    and proto in r.get("proto", "tcp udp").split() and "dest_port" in r
                    and _in_ports(r["dest_port"], port)):
                return True
        return False

    def forwards_to_lan(self, zone, proto, port, dest_zone="lan"):
        """True when traffic from `zone` to a host in `dest_zone` on `proto`/`port` is forwarded."""
        if (zone, dest_zone) in self.forwardings:
            return True
        for r in self.redirects:
            if (r.get("src") == zone and r.get("target", "DNAT").upper() == "DNAT"
                    and proto in r.get("proto", "tcp udp").split() and "src_dport" in r
                    and _in_ports(r["src_dport"], port)):
                return True
        return False


def needed(fw, ports, behind=None, zones=("wifi",)):
    """UCI commands for what is missing. ports is [(proto, port)]; behind is the relay host's LAN address or None (on the node)."""
    cmds = []
    for zone in zones:
        for proto, port in ports:
            if behind is None:
                if not fw.accepts_at_node(zone, proto, port):
                    cmds += ["uci add firewall rule", f"uci set firewall.@rule[-1].name='hams-relay-{proto}-{port}'",
                             f"uci set firewall.@rule[-1].src='{zone}'", f"uci set firewall.@rule[-1].proto='{proto}'",
                             f"uci set firewall.@rule[-1].dest_port='{port}'", "uci set firewall.@rule[-1].target='ACCEPT'"]
            elif not fw.forwards_to_lan(zone, proto, port):
                cmds += ["uci add firewall redirect", f"uci set firewall.@redirect[-1].name='hams-relay-{proto}-{port}'",
                         f"uci set firewall.@redirect[-1].src='{zone}'", "uci set firewall.@redirect[-1].dest='lan'",
                         f"uci set firewall.@redirect[-1].proto='{proto}'", f"uci set firewall.@redirect[-1].src_dport='{port}'",
                         f"uci set firewall.@redirect[-1].dest_ip='{behind}'", f"uci set firewall.@redirect[-1].dest_port='{port}'",
                         "uci set firewall.@redirect[-1].target='DNAT'"]
    if cmds:
        cmds.append("uci commit firewall && /etc/init.d/firewall restart")
    return cmds


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("firewall")
    p.add_argument("--udp", type=int, action="append", default=[])
    p.add_argument("--tcp", type=int, action="append", default=[])
    p.add_argument("--behind")
    p.add_argument("--zones", nargs="+", default=["wifi"])
    a = p.parse_args(argv)
    with open(a.firewall) as f:
        fw = Firewall(f.read())
    cmds = needed(fw, [("udp", x) for x in a.udp] + [("tcp", x) for x in a.tcp], a.behind, a.zones)
    print("\n".join(cmds) if cmds else "OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
