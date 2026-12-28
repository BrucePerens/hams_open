# hams-lab

Lab-side helpers for the hams.com network that run before or after a hardware visit; none ships on a node.

* `tools/aredn_firewall.py`: reads an AREDN node's running firewall (`/etc/config/firewall`) and prints what a relay still
  needs for the broadcast's UDP and HTTP ports, on the node or behind it.
* `tools/aredn_reach_test.py`: two stock AREDN 4.26.10.0 x86-64 nodes joined by a DtD link in QEMU, one relay host behind
  each, running `hams_net_probe` (port 8444, both UDP and HTTP). Passed 2026-12-24. About 5 minutes:

      agent_procs.py run aredn-reach --timeout 900 --mem-max 4G -- python3 -I -u openwrt/hams-lab/tools/aredn_reach_test.py aredn.img stock-25.12.5.img hams_net_probe

  Configuration the relays' nodes need:

  | Node LAN mode | What to set |
  |---|---|
  | Direct (dmz_mode 3, the stock default) | nothing: the node forwards wifi, dtdlink and vpn to lan; peers use the relay's 10.x address |
  | NAT (dmz_mode 0) | a port forward for UDP 8444 and TCP 8444 to the relay (web UI, or `uci -c /etc/config.mesh add_list setup.ports.port='wifi:udp:8444:RELAY:8444:1'`, the same for tcp); peers use the node's mesh address |

  A relay's own outgoing traffic needs nothing in either mode. Only a DtD link was run; wifi and tunnel links get the same
  forwardings from `node-setup` but were not exercised.
