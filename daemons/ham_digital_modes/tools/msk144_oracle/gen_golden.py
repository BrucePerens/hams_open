#!/usr/bin/env python3
"""Regenerate tests/msk144_data/oracle_golden.txt from the oracle: gen_golden.py <msk144_frames> > file.
Each line: message|message sent|77 bits|128 codeword bits|144 channel tones."""
import subprocess, sys
MSGS = ["CQ K1ABC FN42", "K1ABC W9XYZ EN37", "W9XYZ K1ABC -11", "K1ABC W9XYZ R-09", "W9XYZ K1ABC RRR",
        "K1ABC W9XYZ 73", "K1ABC W9XYZ RR73", "CQ KH1/KH7Z", "CQ TEST K1ABC/R FN42", "K1ABC/R W9XYZ EN37",
        "W9XYZ K1ABC/R R FN42", "CQ G4ABC/P IO91", "G4ABC/P PA9XYZ JO22", "PA9XYZ G4ABC/P RR73",
        "CQ PJ4/K1ABC", "PJ4/K1ABC <W9XYZ>", "W9XYZ <PJ4/K1ABC> -11", "<W9XYZ> PJ4/K1ABC RRR",
        "CQ W9XYZ EN37", "HELLO WORLD", "TNX BOB 73 GL", "CQ W1AW AA00", "CQ W1AW RR99", "K1ABC W9XYZ +32",
        "K1ABC W9XYZ -30", "WA9XYZ KA1ABC R 16A EMA", "K1ABC W9XYZ 1D NB"]
for m in MSGS:
    r = subprocess.run([sys.argv[1], m], capture_output=True, text=True).stdout.split("\n")
    print(f"{m}|{r[0]}|{r[1]}|{r[2]}|{r[3]}")
