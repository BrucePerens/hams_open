#!/usr/bin/env python3
"""Regenerate tests/ftx_data/oracle_sweep.txt from the oracle: gen_sweep.py <ftx_frames> > file.
Every table entry and range edge of each message type; each line: message|message sent|77 bits."""
import subprocess, sys
SECS = ("AB AK AL AR AZ BC CO CT DE EB EMA ENY EPA EWA GA GH IA ID IL IN KS KY LA LAX NS MB MDC ME MI MN "
        "MO MS MT NC ND NE NFL NH NL NLI NM NNJ NNY TER NTX NV OH OK ONE ONN ONS OR ORG PAC PR QC RI SB SC SCV "
        "SD SDG SF SFL SJV SK SNJ STX SV TN UT VA VI VT WCF WI WMA WNY WPA WTX WV WWA WY DX PE NB").split()
MULT = ("AL AK AZ AR CA CO CT DE FL GA HI ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE NV NH NJ NM NY NC ND "
        "OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY NB NS QC ON MB SK AB BC NWT NF LB NU YT PEI DC DR FR GD "
        "GR OV ZH ZL").split() + ["X%02d" % i for i in range(1, 100)]
M = []
# Field Day: every section, every class, transmitter counts at both edges of n3=3 and n3=4
for i, s in enumerate(SECS):
    M.append(f"WA9XYZ KA1ABC {'R ' if i % 2 else ''}{1 + i % 32}{'ABCDEF'[i % 6]} {s}")
for n in (1, 16, 17, 32):
    for c in "ABCDEF":
        M.append(f"K1ABC W9XYZ {n}{c} EMA")
        M.append(f"K1ABC W9XYZ R {n}{c} WWA")
M += ["W1AW/P K1ABC 3A NB", "K1ABC W1AW/P R 20B ME"]
# RTTY Roundup: every multiplier, serial edges, RST range, TU and R prefixes
for i, m in enumerate(MULT):
    M.append(f"{'TU; ' if i % 3 == 0 else ''}W9XYZ K1ABC {'R ' if i % 3 == 1 else ''}{529 + 10 * (i % 8)} {m}")
for r in (529, 539, 549, 559, 569, 579, 589, 599):
    M.append(f"K1ABC W9XYZ {r} 0001")
for ser in (1, 9, 10, 99, 100, 999, 1000, 4095, 7999):
    M.append(f"TU; K1ABC W9XYZ R 599 {ser:04d}")
M += ["CQ RU K1ABC FN42", "CQ RU W9XYZ EM12", "TU; PJ4/G8ABC K1ABC 579 7999", "K1ABC <PJ4/G8ABC> R 579 ZL"]
# Telemetry: 71 bits, edges
for t in ("000000000000000000", "000000000000000001", "7FFFFFFFFFFFFFFFFF", "400000000000000000",
          "123456789ABCDEF012", "0000000000000000A0", "555555555555555555", "2AAAAAAAAAAAAAAAAA"):
    M.append(t)
# DXpedition: every report, both hash positions
for r in range(-30, 33):  # odd reports are refused by the oracle too
    M.append(f"K1ABC RR73; W9XYZ <KH1/KH7Z> {r:+03d}")
for c in ("W1AW", "JA1ABC", "3Y0J", "PA3XYZ"):
    M.append(f"{c} RR73; K1ABC <KH1/KH7Z> -02")
    M.append(f"{c} RR73; K1ABC <PJ4/K1XYZ> +00")
# CQ takes only a grid (RR73 is the grid RR73); anything else the oracle sends as free text
for t in ("RRR", "73", "-05", "R-05", "R FN42"):
    M.append(f"CQ K1ABC {t}")
    M.append(f"CQ DX K1ABC {t}")
M += ["CQ K1ABC RR73", "CQ DX K1ABC RR73", "CQ 123 K1ABC RR73"]
# Standard messages: report range both ways, hashed calls in each slot
for r in range(-30, 33):
    M.append(f"K1ABC W9XYZ {r:+03d}")
    M.append(f"W9XYZ K1ABC R{r:+03d}")
for g in ("AA00", "RR99", "FN42", "RR73", "JO22", "IO91"):
    M.append(f"CQ K1ABC {g}")
    M.append(f"K1ABC/R W9XYZ/R R {g}")
    M.append(f"K1ABC/P W9XYZ/P {g}")
for c in ("<K1ABC>", "<G4ABC/P>", "<PJ4/K1XYZ>", "<3DA0XY>"):
    M.append(f"{c} W9XYZ -12")
    M.append(f"W9XYZ {c} R-05")
    M.append(f"{c} W9XYZ RRR")
    M.append(f"CQ {c}")
M += ["CQ NA K1ABC FN42", "CQ ZZ K1ABC FN42", "CQ 000 K1ABC FN42", "CQ 999 K1ABC FN42", "CQ AAAA K1ABC FN42", "CQ A K1ABC FN42"]
# Nonstandard calls (i3=4) with both hash directions, CQ, RRR/RR73/73
for c in ("PJ4/KA1ABC", "G4ABC/QRP", "VE3/W9XYZ", "3DA0XY", "TEST/ABC", "KH1/KH7Z"):
    for t in ("RRR", "RR73", "73", ""):
        M.append(f"<K1ABC> {c} {t}".strip())
        M.append(f"{c} <K1ABC> {t}".strip())
    M.append(f"CQ {c}")
# EU VHF: serial edges, R prefix, grid edges
for serial in (1, 2, 1000, 2047, 2048, 4095, 4096):
    M.append(f"<PA3XYZ> <G4ABC/P> 52{serial:04d} JO22AA")
    M.append(f"<PA3XYZ> <G4ABC/P> R 59{serial:04d} IO91NP")
for g in ("AA00AA", "RR99XX", "JN58TD", "FN31PR"):
    M.append(f"<K1ABC> <W9XYZ> 570001 {g}")
for msg in M:
    out = subprocess.run([sys.argv[1], msg], capture_output=True, text=True).stdout.split("\n")
    sent = out[0]
    if sent.replace("<", "").replace(">", "") != msg.replace("<", "").replace(">", "") and "<" not in msg:  # the oracle cut the text to free text: not the message asked for
        sent = "*** bad message ***"
    print(f"{msg}|{sent}|{out[1]}")
