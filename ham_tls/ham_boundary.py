# SPDX-License-Identifier: AGPL-3.0-or-later
"""Part 97 boundary rules for a hams-node gateway (docs/proposals/IPV6_MEMBER_NETWORK.md, 'AREDN interconnect').
Whatever is forwarded toward the AREDN side goes onto RF, where encryption is forbidden. WireGuard (the internet
overlay) terminates at the gateway; this module renders an nftables ruleset that forwards toward the mesh only
the listed plaintext or integrity-only (ham_tls) services, drops everything else, counts the refusals, and logs
each new flow for station identification."""

DEFAULTS = {
    "mesh_if": "br-dtdlink",  # interface(s) toward AREDN (RF side): a name or a list; hams-node-fw adds the other radios to the set at run time
    "wg_if": "wg-hams",  # WireGuard interface of the overlay; terminates here
    "wg_port": 51820,  # overlay WireGuard listen port (UDP), accepted from the internet side only
    "ham_tls_port": 8443,  # integrity-only TLS (ham_tls); suite enforced by the proxy, never offered encrypted
    "plain_tcp_ports": [80, 2022],  # readable protocols allowed toward the mesh: HTTP, and the hams.com ssh (cipher none; HAM-0003)
    "plain_udp_ports": [53, 8444],  # DNS, and reliable broadcast (signed frames; hams_shared design 1618)
    "ham_prefixes": [],  # IPv6 prefixes of our network (the node's /60): only packets from these are held to the allow-list on the node's own output; hams-node-fw/boundary init add the node's prefix at run time
    "tunnel_mark": 0x97,  # fwmark put on end-to-end encrypted traffic: `ip rule fwmark` sends it to the tunnel-only table (hams-node-rf-route)
    "nflog_group": 97,  # station-identification consumer reads this group (openwrt/hams-node hams-node-station-id)
    "log_backend": "nflog",  # "syslog" for images without nfnetlink_log (AREDN 4.26.10.0 x86-64 has only nf_log_syslog)
}
# Encrypted protocols that are dropped by name in addition to the default drop, so the counter says why.
ENCRYPTED_UDP = (51820, 5525, 500, 4500, 1194, 443, 853)  # WireGuard, AREDN tunnel WireGuard, IKE, IPsec NAT-T, OpenVPN, QUIC/HTTP3, DoQ
ENCRYPTED_TCP = (22, 443, 853, 993, 995, 465, 8883, 1194)  # SSH, HTTPS, DoT, mail TLS, MQTT TLS, OpenVPN
ENCRYPTED_PROTOCOLS = ("esp",)  # IPsec payload encryption (AH is integrity-only and not listed)




# [@ANCHOR: ham_boundary:render_ruleset]
def render_ruleset(config=None):
    """Return the nftables ruleset text for `config` (keys of DEFAULTS; missing keys take the default)."""
    cfg = dict(DEFAULTS)
    cfg.update(config or {})
    def _ports(ports):
        return "{ %s }" % ", ".join(str(int(p)) for p in sorted(set(ports)))

    if cfg["log_backend"] not in ("nflog", "syslog"):
        raise ValueError("log_backend must be nflog or syslog")
    log = 'log group %d prefix "hams-station-id "' % int(cfg["nflog_group"]) if cfg["log_backend"] == "nflog" else 'log prefix "hams-station-id "'
    names = [cfg["mesh_if"]] if isinstance(cfg["mesh_if"], str) else list(cfg["mesh_if"])
    elements = "\n\t\telements = { %s }" % ", ".join('"%s"' % n for n in sorted(set(names))) if names else ""
    mesh = "@rf_ifaces"
    prefixes = "\n\t\telements = { %s }" % ", ".join(sorted(set(cfg["ham_prefixes"]))) if cfg["ham_prefixes"] else ""
    udp_bad = set(ENCRYPTED_UDP) | {int(cfg["wg_port"])}
    tcp_bad = set(ENCRYPTED_TCP)
    tcp_ok = set(cfg["plain_tcp_ports"]) | {cfg["ham_tls_port"]}
    if tcp_ok & tcp_bad or set(cfg["plain_udp_ports"]) & udp_bad:
        raise ValueError("an encrypted service port cannot be allowed toward the mesh")
    return """table inet hams_boundary {
	counter refused_encrypted { }
	counter refused_other { }
	counter forwarded_to_mesh { }

	# every RF-facing interface; the first rules of each chain apply to exactly these (hams-node-fw ensure -r adds a radio when it is found)
	set rf_ifaces {
		type ifname;%(elements)s
	}

	# source prefixes of our network; the node's own mesh traffic (AREDN routing and services, from the mesh addresses) is not ours and is not held to the allow-list
	set ham_src {
		type ipv6_addr;
		flags interval;%(prefixes)s
	}

	chain input {
		type filter hook input priority 0; policy accept;
		# the WireGuard overlay terminates here, from the internet side only; and no encrypted service answers an RF client (administer the node over the
		# hams.com network or its own address off it, never over RF; no exemption)
		iifname %(mesh)s udp dport %(wg_port)d drop
		iifname %(mesh)s udp dport %(udp_bad)s counter name refused_encrypted drop
		iifname %(mesh)s tcp dport %(tcp_bad)s counter name refused_encrypted drop
	}

	chain steer {
		# RF-first routing prefers RF routes, so traffic that is encrypted end to end is marked here and routed through the tunnel-only
		# table instead; it is never steered onto RF. Traffic from the mesh side is not marked.
		type filter hook prerouting priority -150; policy accept;
		iifname %(mesh)s return
		meta l4proto %(protos)s meta mark set %(mark)d
		udp dport %(udp_bad)s meta mark set %(mark)d
		tcp dport %(tcp_bad)s meta mark set %(mark)d
	}

	chain steer_out {
		# the node's own encrypted traffic (config fetch, reports, updates, ham_proxy TLS, WireGuard) gets the same mark, so it is re-routed
		# through the tunnel-only table and never leaves over an RF route
		type route hook output priority -150; policy accept;
		meta l4proto %(protos)s meta mark set %(mark)d
		udp dport %(udp_bad)s meta mark set %(mark)d
		tcp dport %(tcp_bad)s meta mark set %(mark)d
	}

	chain output {
		# whatever routing decided, encrypted traffic never leaves on an RF interface, from anyone
		type filter hook output priority 0; policy accept;
		oifname != %(mesh)s accept
		oifname %(mesh)s meta l4proto %(protos)s counter name refused_encrypted drop
		oifname %(mesh)s udp dport %(udp_bad)s counter name refused_encrypted drop
		oifname %(mesh)s tcp dport %(tcp_bad)s counter name refused_encrypted drop
		# replies from the node's own listeners on those ports carry them as the source port
		oifname %(mesh)s udp sport %(udp_bad)s counter name refused_encrypted drop
		oifname %(mesh)s tcp sport %(tcp_bad)s counter name refused_encrypted drop
		# the node's own mesh traffic (OLSR, Babel, DHCP, NTP, AREDN services) comes from mesh addresses and is plaintext by design: it passes;
		# traffic from our network's addresses is default-deny beyond the readable allow-list
		oifname %(mesh)s ip6 saddr @ham_src goto ham_output
	}

	chain ham_output {
		tcp dport %(tcp_ok)s accept
		udp dport %(udp_ok)s accept
		ct state established,related accept
		# integrity-only IPsec AH, neighbour discovery and ping, and BGP (authenticated by AH)
		meta l4proto { ah, icmp, icmpv6 } accept
		tcp dport 179 accept
		counter name refused_other drop
	}

	chain forward {
		type filter hook forward priority -10; policy accept;
		oifname != %(mesh)s accept
		# AREDN mesh transit (in on RF, out on RF, neither from nor to our /60) is other people's traffic and passes untouched
		iifname %(mesh)s oifname %(mesh)s meta nfproto ipv4 accept
		iifname %(mesh)s oifname %(mesh)s meta nfproto ipv6 ip6 saddr != @ham_src ip6 daddr != @ham_src accept
		# encrypted traffic never leaves toward RF
		oifname %(mesh)s meta l4proto %(protos)s counter name refused_encrypted drop
		oifname %(mesh)s udp dport %(udp_bad)s counter name refused_encrypted drop
		oifname %(mesh)s tcp dport %(tcp_bad)s counter name refused_encrypted drop
		# replies from the node's own listeners on those ports carry them as the source port
		oifname %(mesh)s udp sport %(udp_bad)s counter name refused_encrypted drop
		oifname %(mesh)s tcp sport %(tcp_bad)s counter name refused_encrypted drop
		# only listed readable or integrity-only services are forwarded; each new flow is logged for station ID
		oifname %(mesh)s tcp dport %(tcp_ok)s ct state new %(log)s counter name forwarded_to_mesh accept
		oifname %(mesh)s udp dport %(udp_ok)s ct state new %(log)s counter name forwarded_to_mesh accept
		oifname %(mesh)s ct state established,related counter name forwarded_to_mesh accept
		oifname %(mesh)s icmp type echo-request accept
		oifname %(mesh)s icmpv6 type echo-request accept
		oifname %(mesh)s counter name refused_other drop
	}
}
""" % {
        "mesh": mesh, "elements": elements, "prefixes": prefixes, "mark": int(cfg["tunnel_mark"]), "wg_port": int(cfg["wg_port"]), "log": log,
        "protos": "{ %s }" % ", ".join(ENCRYPTED_PROTOCOLS), "udp_bad": _ports(udp_bad), "tcp_bad": _ports(tcp_bad),
        "tcp_ok": _ports(tcp_ok), "udp_ok": _ports(cfg["plain_udp_ports"]),
    }
