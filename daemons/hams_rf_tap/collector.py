#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""RF tap collector (HAM-0031): takes the pcapng streams RF nodes push and sends them on, live, to anyone who connects.

    collector.py [--listen ADDR] [--nodes PORT] [--viewers PORT]
    nc collector.example.org 7374 | wireshark -k -i -        (or: | tcpdump -n -r -)

No login and no stored history. Everything it receives is public. Python standard library only."""
import argparse
import asyncio
import struct

SHB, IDB, EPB = 0x0A0D0D0A, 1, 6
MAX_BLOCK = 70000
BEHIND = 4 << 20  # a viewer with this much unsent is skipped until it catches up
SECTION = struct.pack("<IIIHHQI", SHB, 28, 0x1A2B3C4D, 1, 0, 2**64 - 1, 28)


# [@ANCHOR: hams_rf_tap_collector_class]
class Collector:
    # [@ANCHOR: hams_rf_tap_collector_init]
    def __init__(self):
        self.interfaces = {}  # IDB block (callsign and interface name) -> number in the merged stream
        self.viewers = set()

    # [@ANCHOR: hams_rf_tap_collector_send]
    def send(self, block, always=False):
        for writer in self.viewers:
            if always or writer.transport.get_write_buffer_size() < BEHIND:
                writer.write(block)

    # [@ANCHOR: hams_rf_tap_collector_node]
    async def node(self, reader, writer):
        """One node's stream: renumber its interfaces into the merged stream and acknowledge each packet."""
        numbers, received, opened = [], 0, False
        try:
            while True:
                head = await reader.readexactly(8)
                kind, length = struct.unpack("<II", head)
                if length < 12 or length % 4 or length > MAX_BLOCK:
                    break
                block = head + await reader.readexactly(length - 8)
                if not opened:
                    if kind != SHB or block[8:12] != SECTION[8:12]:
                        break
                    opened = True
                elif kind == IDB:
                    if block not in self.interfaces:
                        self.interfaces[block] = len(self.interfaces)
                        self.send(block, always=True)
                    numbers.append(self.interfaces[block])
                elif kind == EPB and length >= 32:
                    local = struct.unpack_from("<I", block, 8)[0]
                    if local >= len(numbers):
                        break
                    self.send(block[:8] + struct.pack("<I", numbers[local]) + block[12:])
                    received += 1
                    writer.write(struct.pack("<Q", received))
                    await writer.drain()
        except (asyncio.IncompleteReadError, ConnectionError):
            pass
        finally:
            writer.close()

    # [@ANCHOR: hams_rf_tap_collector_viewer]
    async def viewer(self, reader, writer):
        writer.write(SECTION + b"".join(self.interfaces))
        self.viewers.add(writer)
        try:
            while await reader.read(4096):
                pass
        except ConnectionError:
            pass
        finally:
            self.viewers.discard(writer)
            writer.close()


# [@ANCHOR: hams_rf_tap_collector_main]
async def serve(listen, nodes, viewers):
    collector = Collector()
    servers = [await asyncio.start_server(collector.node, listen, nodes),
               await asyncio.start_server(collector.viewer, listen, viewers)]
    print("nodes %d viewers %d" % tuple(s.sockets[0].getsockname()[1] for s in servers), flush=True)
    await asyncio.gather(*(s.serve_forever() for s in servers))


# [@ANCHOR: hams_rf_tap_collector_cli]
def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--listen", default=None, help="address to listen on (default: all)")
    parser.add_argument("--nodes", type=int, default=7373)
    parser.add_argument("--viewers", type=int, default=7374)
    args = parser.parse_args()
    asyncio.run(serve(args.listen, args.nodes, args.viewers))


if __name__ == "__main__":
    main()
