# hams-node-hosts tools

`node_limits.py` turns lab measurements into the per-node-model name limit (to-do `hams-net-host-tables-node-hardware-limits`).

Hardware step, on an AREDN node with `hams-node-hosts` running (needs dnsmasq's pid and a writable copy of the hosts file dnsmasq reads):

    python3 node_limits.py measure --hosts /var/run/hams/hosts.d/hosts --pid $(pidof dnsmasq) --server <node-ip>:53 --model <model> > <model>.jsonl
    python3 node_limits.py limit *.jsonl

On an AREDN node add `--hostsdir /var/run/arednlink/hosts`: each size then also records `hostsdir_s`, the time dnsmasq
takes to read a new file of `--hostsdir-lines` names (default 100) in arednlink's directory while the table is loaded, and
`limit` holds it to the same `--reload-s` budget. The tool removes its probe file.

Stop `hams-node-hosts` first so it does not rewrite the file during the run. `limit` prints `{default: 8000, models: {...}}`;
set the node's name limit (`hams_node_hosts` UCI option and the D10 constant) from the entry for the model. The records are
replayable: re-run `limit` with another budget (`--reload-s`, `--rss-frac`) without touching a node.
Budget and interpolation rules are in the docstring; they are design choices, change them in place if Bruce decides otherwise.
