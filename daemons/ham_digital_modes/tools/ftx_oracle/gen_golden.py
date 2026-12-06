#!/usr/bin/env python3
"""Regenerate tests/ftx_data/oracle_golden.txt from the oracle: gen_golden.py <ftx_frames> > file.
Each line: message|message sent|77 bits|79 FT8 tones|103 FT4 tones."""
import subprocess, sys
MSGS = ["CQ K1ABC FN42", "K1ABC W9XYZ -12", "W9XYZ K1ABC R-09", "K1ABC W9XYZ RR73", "W9XYZ K1ABC 73",
        "CQ DX K1ABC FN42", "CQ 123 K1ABC FN42", "K1ABC/R W9XYZ R FN42", "K1ABC/P W9XYZ JO22",
        "K1ABC W9XYZ/P RRR", "QRZ K1ABC", "HELLO WORLD", "TNX BOB 73 GL", "K1ABC W9XYZ", "CQ POTA K1ABC EM12",
        "G4ABC PA9XYZ R+10", "TEST 123 /+-.", "K1ABC W9XYZ +32", "K1ABC W9XYZ -30", "DE W1AW", "CQ K1ABC",
        "W9XYZ K1ABC RRR", "CQ W1AW AA00", "CQ W1AW RR99", "W9XYZ K1ABC R+00", "3Y0J K1ABC -05", "R2D K1ABC IO91",
        # DXpedition (0.1), Field Day (0.3/0.4), telemetry (0.5), hashed calls in types 1/2
        "K1ABC RR73; W9XYZ <KH1/KH7Z> -08", "N1ABC RR73; PJ4/K1XYZ <W9XYZ> +12", "K1ABC RR73; W9XYZ <G4ABC> +32",
        "K1ABC RR73; W9XYZ <G4ABC> -30", "K1ABC RR73; W9XYZ <G4ABC> -07",
        "WA9XYZ KA1ABC R 16A EMA", "WA9XYZ KA1ABC 6A WI", "K1ABC W9XYZ R 32F DX", "W1AW/P K1ABC 17B SB",
        "K1ABC W9XYZ 1D NB", "K1ABC W9XYZ R 10C PE",
        "0123456789ABCDEF01", "7FFFFF123456789ABC", "ABC", "123",
        "<K1ABC> W9XYZ -12", "W9XYZ <K1ABC> RR73", "<K1ABC> <W9XYZ> R FN42", "CQ <K1ABC>",
        # RTTY Roundup (3)
        "TU; W9XYZ K1ABC R 579 MA", "K1ABC G8ABC 559 0013", "W9XYZ K1ABC R 599 ZH", "TU; K1ABC W9XYZ 529 ZL",
        "K1ABC PJ4/G8ABC 579 CA", "TU; W9XYZ K1ABC 589 7999", "K1ABC W9XYZ R 549 0001", "W9XYZ K1ABC 579 X99",
        # nonstandard calls (4)
        "<WA9XYZ> PJ4/KA1ABC RR73", "<W9XYZ> G4ABC/QRP", "CQ PJ4/KA1ABC", "PJ4/KA1ABC <W9XYZ> 73",
        "<K1ABC> VE3/W9XYZ RRR", "<W1AW> 3DA0XY RR73", "CQ LZ1ABC/P", "<K1ABC> TEST/ABC", "W9XYZ/QRP <K1ABC>",
        # EU VHF (5)
        "<PA3XYZ> <G4ABC/P> R 590003 IO91NP", "<PA3XYZ> <G4ABC/P> 520001 JO22AA", "<K1ABC> <W9XYZ> R 592047 AA00XX"]
for m in MSGS:
    r = subprocess.run([sys.argv[1], m], capture_output=True, text=True).stdout.split("\n")
    print(f"{m}|{r[0]}|{r[1]}|{r[2]}|{r[3]}")
