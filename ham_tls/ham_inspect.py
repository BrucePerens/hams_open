# SPDX-License-Identifier: AGPL-3.0-or-later
"""nftables table that feeds the RF packet inspector (HAM-0023, daemons/hams_flow_inspect).
Only packets that touch an RF interface (the set rf_ifaces) on an inspected port reach the queue, so a host with no RF interface
matches nothing. RF-in RF-out mesh transit is never queued (E10). The queue rule has no bypass: with the inspector stopped, those
packets are dropped (fail closed toward RF). The inspector sets bit PASS in the packet mark when a flow passed; the mark chains copy
it into the conntrack mark so the rest of the flow skips the queue."""

DEFAULTS = {
    "queue": 97,  # nfnetlink_queue number the inspector binds (hams_flow_inspect --queue)
    "tcp_ports": [80, 2022, 8443],  # plain HTTP, hams.com ssh, ham:// TLS; the HAM-0003 allow-list
    "udp_ports": [53, 8443, 8444],  # DNS, QUAC (HAM-0029), and the reliable broadcast port
    "pass_bit": 0x80000000,
    "rf_ifaces": [],  # hams-node-fw adds a radio to the set at run time
}


# [@ANCHOR: ham_inspect:render_inspect_table]
def render_inspect_table(config=None):
    """Return the nftables text of table inet hams_inspect for `config` (keys of DEFAULTS)."""
    cfg = dict(DEFAULTS)
    cfg.update(config or {})
    queue, bit = int(cfg["queue"]), int(cfg["pass_bit"])
    ports = {"tcp": "{ %s }" % ", ".join(str(int(p)) for p in sorted(set(cfg["tcp_ports"]))),
             "udp": "{ %s }" % ", ".join(str(int(p)) for p in sorted(set(cfg["udp_ports"])))}
    names = sorted(set(cfg["rf_ifaces"]))
    elements = "\n\t\telements = { %s }" % ", ".join('"%s"' % n for n in names) if names else ""

    def queue_rules(sides):
        rules = []
        for side in sides:
            for proto in ("tcp", "udp"):
                for field in ("dport", "sport"):
                    rules.append("\t\t%s %s %s %s ct mark & 0x%x == 0 queue num %d" % (side, proto, field, ports[proto], bit, queue))
        return "\n".join(rules)

    def mark_rules(sides):
        return "\n".join("\t\t%s meta mark & 0x%x != 0 ct mark set ct mark | 0x%x" % (s, bit, bit) for s in sides)

    both = ("iifname @rf_ifaces", "oifname @rf_ifaces")
    return """table inet hams_inspect {
	set rf_ifaces {
		type ifname;%(elements)s
	}

	chain queue_forward {
		type filter hook forward priority -11; policy accept;
		# mesh transit (in on RF, out on RF) is not ours to read
		iifname @rf_ifaces oifname @rf_ifaces return
%(q_forward)s
	}

	chain queue_output {
		type filter hook output priority -11; policy accept;
%(q_output)s
	}

	chain queue_input {
		type filter hook input priority -11; policy accept;
%(q_input)s
	}

	chain mark_forward {
		type filter hook forward priority -9; policy accept;
%(m_forward)s
	}

	chain mark_output {
		type filter hook output priority -9; policy accept;
%(m_output)s
	}

	chain mark_input {
		type filter hook input priority -9; policy accept;
%(m_input)s
	}
}
""" % {"elements": elements, "q_forward": queue_rules(both), "q_output": queue_rules(("oifname @rf_ifaces",)),
       "q_input": queue_rules(("iifname @rf_ifaces",)), "m_forward": mark_rules(both),
       "m_output": mark_rules(("oifname @rf_ifaces",)), "m_input": mark_rules(("iifname @rf_ifaces",))}
