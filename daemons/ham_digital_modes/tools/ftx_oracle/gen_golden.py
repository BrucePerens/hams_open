#!/usr/bin/env python3
"""Regenerate tests/ftx_data/oracle_golden.txt from the oracle: gen_golden.py <ftx_frames> > file.
Each line: message|message sent|77 bits|79 FT8 tones|103 FT4 tones."""
import subprocess, sys
MSGS = ["CQ K1ABC FN42", "K1ABC W9XYZ -12", "W9XYZ K1ABC R-09", "K1ABC W9XYZ RR73", "W9XYZ K1ABC 73",
        "CQ DX K1ABC FN42", "CQ 123 K1ABC FN42", "K1ABC/R W9XYZ R FN42", "K1ABC/P W9XYZ JO22",
        "K1ABC W9XYZ/P RRR", "QRZ K1ABC", "HELLO WORLD", "TNX BOB 73 GL", "K1ABC W9XYZ", "CQ POTA K1ABC EM12",
        "G4ABC PA9XYZ R+10", "TEST 123 /+-.", "K1ABC W9XYZ +32", "K1ABC W9XYZ -30", "DE W1AW", "CQ K1ABC",
        "W9XYZ K1ABC RRR", "CQ W1AW AA00", "CQ W1AW RR99", "W9XYZ K1ABC R+00", "3Y0J K1ABC -05", "R2D K1ABC IO91"]
for m in MSGS:
    r = subprocess.run([sys.argv[1], m], capture_output=True, text=True).stdout.split("\n")
    print(f"{m}|{r[0]}|{r[1]}|{r[2]}|{r[3]}")
