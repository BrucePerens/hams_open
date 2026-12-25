# QUAC against HTTP/TCP and today's datagrams on a simulated half-duplex band (2026-12-25)

Measurement only; not for merge. No radio. ham_quac as of #4610.

## Fetch of a whole file (time s until the file is whole / airtime s / turnarounds)

| bit/s, loss | size | HTTP/TCP (measured) | QUAC cold | QUAC resumed |
|---|---|---|---|---|
| 300, 0% | 4 KB | 187 / 191 / 9 | 174 / 171 / 9 | 132 / 130 / 7 |
| 300, 10% | 4 KB | 210 / 209 / 9 | 272 / 184 / 9 | 197 / 131 / 7 |
| 300, 0% | 64 KB | 1986 / 2038 / 63 | 1992 / 1958 / 113 | 1954 / 1920 / 113 |
| 300, 10% | 64 KB | 2326 / 2304 / 75 | 3223 / 2179 / 127 | 3098 / 2101 / 123 |
| 1200, 0% | 4 KB | 38 / 58 / 7 | 42 / 41 / 3 | 33 / 32 / 3 |
| 1200, 10% | 4 KB | 38 / 57 / 7 | 58 / 47 / 5 | 33 / 32 / 3 |
| 1200, 0% | 64 KB | 518 / 509 / 33 | 485 / 474 / 37 | 476 / 465 / 37 |
| 1200, 10% | 64 KB | 582 / 571 / 39 | 647 / 536 / 53 | 640 / 518 / 53 |
| 9600, 0% | 4 KB | 6.1 / 5.6 / 5 | 5.4 / 5.1 / 1 | 4.2 / 3.9 / 1 |
| 9600, 10% | 4 KB | 8.0 / 6.3 / 7 | 5.4 / 5.1 / 1 | 4.2 / 3.9 / 1 |
| 9600, 0% | 64 KB | 65 / 62 / 10 | 61 / 59 / 7 | 59 / 57 / 7 |
| 9600, 10% | 64 KB | 76 / 70 / 19 | 81 / 66 / 21 | 86 / 64 / 23 |

## Pushed delta, 388-byte datagram with IP/UDP (time s / airtime s), 0% then 10% loss

QUAC rows are the real stack, one connection per neighbour, one after another. The last two rows are **MODELLED**.

| neighbours, how | 300 | 1200 | 9600 |
|---|---|---|---|
| 1, QUAC cold | 54/54, 71/62 | 14/13, 18/15 | 2.0/1.7, 3.1/1.9 |
| 1, QUAC resumed | 20/19, 68/22 | 5.8/4.9, 18/5.4 | 1.5/0.6, 5.3/0.7 |
| 1, QUAC open connection | 14/13, 46/16 | 3.6/3.3, 12/3.9 | 0.7/0.4, 3.3/0.5 |
| 1, UDP datagram (today) | 10/10, 19/12 | 2.6/2.6, 9.4/3.0 | 0.3/0.3, 6.7/0.4 |
| 5, QUAC cold | 269/268, 381/312 | 68/67, 97/78 | 9.8/8.4, 17/9.7 |
| 5, QUAC resumed | 102/97, 296/105 | 29/24, 78/26 | 7.5/3.0, 23/3.3 |
| 5, QUAC open connection | 68/66, 252/79 | 18/17, 65/20 | 3.6/2.1, 18/2.5 |
| 5, UDP unicast (today, modelled) | 52/52, 89/61 | 13/13, 43/15 | 1.6/1.6, 30/1.9 |
| 5, one radio broadcast (modelled) | 10/10, 47/19 | 2.6/2.6, 33/4.9 | 0.3/0.3, 29/0.6 |

## How the band is modelled

* One end transmits at a time. A change of transmitter costs 0.3 s. Carrier sense is ideal: **no collisions**, which flatters
  whatever talks most from both ends (TCP's acknowledgements above all). QUAC timers that expire together are sent one after the other.
* Each packet is lost on its own with the given chance. No bit errors, capture or hidden stations. No link-layer framing or
  retransmission (no AX.25, no modem preamble beyond the 0.3 s). Airtime counts IPv4 + UDP/TCP headers and everything above.
* TCP: the real Linux stack and curl, two network namespaces joined by tun devices (`tcp_band.py`), MTU 1228, plain HTTP, real time.
  A station keeps the channel while it has packets queued, at most 30 s when the other waits; queue of 50 packets (none dropped).
  Airtime includes spurious retransmissions that drain after curl has the file (why airtime can exceed time at 1200).
  One run at 0% loss, median of 5 seeds at 10%.
* QUAC: the real ham_quac client and server in virtual time (`tests/vs_bcast.rs`), same HTTP request and response bytes inside the
  stream. Fetch: median of 21 seeds at 10%; push: mean of 21.
* TCP and QUAC use different implementations of the same band rules.
* Datagrams: frame sizes from the real `hams_net_bcast::flood::encode_frame`; loss repair **modelled** as the next 60 s hello, list,
  get-head, push; mean of 2001 trials. The broadcast has no repair of its own beyond that. 5 neighbours all in range of one transmitter.
* Plain HTTP authenticates no peer and sends no certificate; QUAC does both. The fetched files are signed either way.

## Recommendation

Do not move reliable broadcast to QUAC for throughput. Fetch: without loss QUAC saves 4 to 8% airtime on 64 KB (up to 30% time on
4 KB resumed); with 10% loss its time is worse at 300 and 1200 (64 KB: +39% and +11%), though airtime stays 5 to 9% lower, so the
cost is idle waiting on its quiet timers (inference, not traced). Push: QUAC costs more airtime than today's datagram in every case (open
connection about +25 to 30%; cold about 5 times). With loss at 1200 and 9600 some QUAC rows finish sooner, only because today's
repair waits for a 60 s hello (modelled).
The large gain for several neighbours is a real radio broadcast (about 1/5 of the airtime at 5), which QUAC cannot give.
Worth a separate look: QUAC's loss timers and one-packet flight at 300 bit/s.

## Run

    cargo test --release --test vs_bcast -- --nocapture
    vs_tcp/run.sh OUT_DIR        # about 45 minutes, needs unprivileged user namespaces and /dev/net/tun
