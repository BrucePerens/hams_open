# hams-lab

Lab-side helpers for the hams.com network that run before or after a hardware visit; none ships on a node.

* `tools/aredn_firewall.py`: reads an AREDN node's UCI firewall (stock 4.26.10.0 copy in `tests/data`) and prints the rules or port
  forwards a relay needs for the broadcast's UDP and HTTP ports (to-do `hams-net-bcast-aredn-reachability`). Static finding,
  from the release image: the mesh zones reject input except the node's own services, and nothing forwards mesh -> lan, so a
  relay behind a node needs a `redirect` per port and a relay on the node needs a `rule` per port. Whether connection tracking
  lets a reply through without them is for the on-node run of `hams_net_probe` (`daemons/hams_net_bcast`).
